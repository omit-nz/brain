# Local web host: the daemon serves brain's views on this computer

Status: design, not built. Revision 4, 22 December 2026. Written against `origin/main` at `105ee05f`, with open PRs 278 (question windows on Windows and Linux), 392 (guided import) and 393 (`brain connect chatgpt`, read at `8dad485a`). The PR lists what each revision changed.

brain ships no desktop app. It runs as a background app, and what a person sees of it is a set of local web views in their own browser. This spec is the host: where the views are served, who may see them, the first views, and how later ones plug in.

## Why

On Windows a person meets brain through a PowerShell line, a console question at the end of the installer (PR 393) and commands. The yes or no window that principle 3 relies on opens on macOS only (`brain_platform::dialog::supported`). A browser is on every computer brain runs on, and a page can show what brain is doing and walk a person through setup, connect and import. A page is also the easiest thing on a computer to reach by mistake: by another program, another user of the computer, or a web site the person has open. This spec is mostly about that.

## Vision

- Serves 3 (no commands). On Windows, where no system window opens yet, setup, connect and import happen in a view: the installer opens setup, the Start menu entry and the agent's `open_view` tool open status, and every step is a press. The commands stay for power users and tests.
- Serves 2 (never in the way). The host runs on threads of its own, holds no lock a save or hook waits on, and opens a tab only at the end of an install or when the person or their agent asks. If it cannot listen, the daemon runs on without it.
- Serves 5 (local first). Loopback only, nothing loaded from or sent off the computer, every view's code inside the signed release.
- Serves 6 (consent comes first). A page load changes nothing; every change is a press, and a press never stands in for a yes that needs a window today. Note text, room posts and another brain's words are shown as text, never run.
- Serves 1 and 8: the person's own browser and notes folder; "from the next release" until it ships.
- Bends 3 in two places: a view opened from a bookmark shows no data and says to open it from brain, and where the browser cannot read the launch file the fallback is an address `brain open` prints at a terminal.

## What exists (read on origin/main at 105ee05f)

- `brain daemon` (`brain/src/daemon.rs`): `run()` loops over `serve()` and, after an update, calls `process::replace`. `serve()` takes `daemon.lock`, then `writer.lock`, then loads the config (`daemon.rs:540-544`), so a daemon cannot start before setup. `serve()` returns, to be called again, when the config names another notes folder, and waits while the folder's drive is missing. On Unix `process::replace` execs; on Windows it runs the new release as a child and waits for it (`brain-platform/src/process.rs:27-33`).
- `cli::start` (`cli.rs:2149`) loads the launchd agent, refuses off macOS (`cli.rs:2150`) and needs the config (`cli.rs:2163`); `start_refuses_without_a_config_or_index` (`tests/it/service.rs:183`) holds that. `Launchctl::start` boots out a running agent first (`service.rs:138`). `brain setup` (`setup.rs:269-276`) and `brain init` (`cli.rs:1196`) start or restart the daemon. The macOS install starts nothing (`pkg/scripts/postinstall`). The daemon first makes the data folder through `lock_file`, under the umask (`fs.rs:595`).
- `brain_platform::ipc`: a `0600` Unix socket in the data folder, or in a private folder under `/tmp` when the path is too long; on Windows a named pipe with a random name, `PIPE_REJECT_REMOTE_CLIENTS` and an access list of this user, its name in a user only file. The endpoint name is fixed (`infer.sock`, `infer.pipe`). `Server::drop` removes the whole `/tmp` folder (`ipc.rs:174-175`), `ipc::clear` takes only the data folder (`ipc.rs:208`), and a Windows pipe read has no deadline (`ipc.rs:448-452`).
- `brain status` prints, or with `--json` writes, the daemon, models, index counts, notices, vault and version; the JSON names no plugin and no connected tools. There is no agent `status` tool.
- `callers::at_terminal()` (`callers.rs:45`) says whether a person is at the terminal, faked by `BRAIN_TEST_TERMINAL` in debug builds.
- Test stubs: `BRAIN_OPEN` is read in debug builds only (`meetings.rs:166-170`), as is `daemon::test_ms`; `BRAIN_LAUNCHCTL` is read in every build (`cli.rs:2137-2140`). `fn confined` (`tests/it/main.rs:97`) sets them for tests; the repo rule over it (`brain-repo-rules/tests/rules.rs:1068-1075`) checks only that it does.
- PR 393 adds `brain_platform::task` (a per user logon task on Windows) and `write_user_only`, `lock_to_user`, `create_dir_user_only`. PR 278 adds the Windows and Linux windows and the visible window station check.
- `tunnel-client`'s status page (PR 229) is the seed: with no sign in, on port 8080 any user of the computer can read it, and moved onto a user only Unix socket it "has no page to open in a browser". A page with no sign in must not sit on a port, and a page on a socket is no page for a person.
- `crates/brain` is a binary with a small library (`lib.rs`); the binary's modules cannot be reached by `tests/it`. `brain-repo-rules` bars `hyper` and seven other HTTP clients outside the usage report, and scans what a person reads for dashes and emojis.
- `docs/omit/specs/2026-12-10-other-ai-tools-design.md` says brain "opens no port and gains no listener" (lines 15, 48, 120).

## Container check

The views stay a local web host; this is decided. The alternatives fall short:

- **A status page written to a file.** Stale once written, and a `file:` page cannot ask the daemon or send anything back, so setup, connect and import cannot happen in it.
- **Native windows.** A toolkit per system: three codebases, each signed and tested, and a larger binary every update downloads. brain has one yes or no window, on macOS, and the others are in review (PR 278). Forms, progress and a file drop are far past a yes or no. The ask is no desktop app.
- **No views.** A person on Windows with no AI tool connected has no agent to ask, so the first connect is a command, and only `brain status` shows what brain does. Principle 3 stays unmet where most people are.

A browser is on every computer brain runs on, the views are one set of files, and those files ship in the signed binary. The cost is "Who is at the keyboard" below.

This replaces the "no listener" lines of the other AI tools spec for loopback views only: no listener reachable from off the computer, no OAuth, no relay, and ChatGPT still reaches brain through OpenAI's tunnel, not this host.

## Design

### What hosts it

The existing daemon. No new process, service or window.

**The host's life.** `run()` makes the data folder private (`create_dir_private`), takes `daemon.lock`, and starts the host and the control endpoint once, before its loop over `serve()`. So the host outlives a change of notes folder and a missing drive, and status can say "waiting for your notes folder". When `serve()` returns an installed version, `run()` stops the host and the control endpoint and lets go of `daemon.lock`, in that order, before `process::replace`: on Windows that call runs the new release as a child of this process, so anything still held would block it. An update ends every session.

**Before setup.** While there is no config the daemon holds `daemon.lock`, serves the views and checks for a config every 2 seconds. Once there is one it takes `writer.lock` and opens the notes folder as `serve()` does now. It holds no `writer.lock` while it waits, so a terminal `brain setup` builds the index as today. `cli::start` no longer needs a config (it builds the index first only when there is one), so `brain open` can load the launchd agent before setup; the no config half of `start_refuses_without_a_config_or_index` goes. `brain setup` and `brain init` cannot tell from `daemon.lock` who holds it, so they do not guess: with no config before, where the service is supported and brain runs from its install folder, they start the agent as the released brain does, always. A waiting daemon under launchd is started again on this release and finds the config; one in a terminal keeps `daemon.lock`, and the agent's daemon takes over when it ends. An open page loses its session, as at an update. What setup and init say of the daemon is decided in one place, `cli::after_setup`, from what they did and whether one runs, and the person reads exactly one line on it: the installed brain's start on a first setup, or on a later one its restart of a loaded agent; else, when a daemon runs (one by hand, waiting for a config or not), that a brain is already running and goes on as the release it started as until it is stopped and started again; else, on an installed Mac, that `brain start` starts it, and elsewhere the `brain daemon` hint. Setup's own "was not restarted" line is gone: it said the same thing again, and on an installed Mac it followed a start. With no config, `brain start` says the daemon waits for `brain setup`. An unreadable config is not a missing one: the daemon says why and ends, as before.

**A view never starts or restarts the daemon that serves it.** Setup from a view runs `brain setup`'s steps except `start_daemon` and `restart_daemon`; the daemon sees the config and goes on into `serve()`.

**The server.** `brain::web`, a module of brain's library so `tests/it` can start it. It takes its view table, handlers, session check, clock (`brain_platform::clock::Clock`) and limits as arguments; the binary passes the real ones, tests their own. The session store, the launch codes, the launch file and the function that answers a control message are in `brain::web` too; the binary only binds the endpoint and passes each message to it. A handler that changes something calls the function the command uses (`setup`, `connect`, `import::provider::run`), which takes its own locks; a request never holds `writer.lock` or `daemon.lock`. Work longer than a second answers with a job whose progress the page asks for. It is hand written HTTP/1.1 over `std::net`: the `hyper` rule stays, and the server needs only `GET`, `POST`, one request a connection, fixed routes and fixed caps. The view files live in `crates/brain/web/`.

**Limits**, from the first commit:

- 10 seconds to send the request line and headers, at most 16 KiB.
- Everything is checked from the headers, in this order: their form, Host, Origin, then the route, its method, its session, and last the length and the route's cap. So an API route without a live token answers 401 whatever its length says. A refused request is answered from its headers and its body is never read as one; what the client still sends is read and thrown away until it closes, for at most a second, so that closing with it unread does not reset the connection before the answer arrives. Every answer from a connection's own thread ends that way; the 503 past the connection cap, sent by the accept loop, does not wait.
- A body needs `Content-Length`, and only a `POST` may have one: a `GET` with a `Content-Length` above 0 is refused from its headers. Any `Transfer-Encoding`, two `Host`, two `Origin`, two `Content-Length` or two `Authorization` headers are refused, two equal ones too. A bare CR or LF, or any other control character, left in the request line, or in a header value other than a tab, after the split on CRLF is a 400: servers do not agree on where such a line ends.
- A body cap per route in the view table, 1 MiB unless the route says more; only the import upload does (4 GiB). 10 seconds without a byte while a body arrives.
- `/session` takes at most 1 KiB, all within the same 10 seconds as the headers.
- 10 seconds without the client taking a byte while an answer is sent.
- 16 connections at once, `Connection: close` on every answer. Dropping the host waits for a handler that is running and lets no other start, so no change runs once the host is let go of on an update. The drop wakes the accept thread by connecting to it; if that cannot end the thread within 10 seconds (no file descriptors, say), it says so on stderr and goes on, so `daemon.lock` is let go of and an update starts. Nothing the thread still holds can run, as the host is closed first. The control endpoint's drop is bound the same way, by the same helper.

Another user of the computer can hold all 16 connections, each for up to 10 seconds, again and again, so the views stop answering while they do. They read and change nothing this way; noted, not closed.

### Bind address: 127.0.0.1, a port the system picks

The host binds `127.0.0.1`, port 0, never `0.0.0.0`, `::` or a named interface; a repo rule holds the bind. Loopback is the one address no other machine can reach and no firewall rule opens, and Windows asks no firewall question for it. `127.0.0.1` and not `localhost`, which can resolve to `::1` or elsewhere, because the Host check is exact. No fixed port: one can be taken, and a bookmark to it carries no session. The port comes to the launcher over the control endpoint each time, never from a file.

### Who is at the keyboard

A browser on the same computer is not proof of the person. Another user of the computer can connect to any loopback port, a web site in the person's browser can send requests to `127.0.0.1` (a form post, or DNS rebinding), and a program the person runs can too.

What brain can prove is the user account, through its private channel: a socket only this user can open, or a pipe whose access list holds this user alone. A browser cannot speak to either, which is why `tunnel-client`'s page on a socket was no page. So the private channel proves the account, and a one time code carries that proof into the browser. A session proves the user account, not the person: any program running as the user can get one, as it can read the notes folder. That is why a press never stands in for a window's yes (below).

1. **Launch.** Something running as the person asks the daemon over the control endpoint to open a view: `brain open <view>`, the agent's `open_view` tool, the Start menu entry (which runs `brain open`), or the installer. The daemon makes a launch code (32 bytes from `getrandom`), good once for 60 seconds. Its minute is held twice: by the clock `brain::web` is given, which covers a computer that slept, and by a timer of real time started with the code, which ends it after 61 seconds if it is unspent, whatever the clock says, and so covers a clock set back. Both `open` and `code` start one. A spent code keeps nothing to compare with, and is remembered as spent for 5 minutes, longer than a launcher waits to ask. `brain open` with no view named opens `setup` while brain is not set up, and `status` otherwise. Until task 5 adds `setup`, it always opens `status`.
2. **Launch file.** The daemon locks `web/` in the data folder to this user first (`create_dir_user_only`), then writes `web/open-<random>.html` in it with `write_atomic` and `Privacy::Private`, so the file is private from its first byte and its rights are never changed after. It holds one line: a refresh to `http://127.0.0.1:<port>/<view>#c=<code>`. The launcher hands the file to the default browser, so the code is on no command line (Linux shows every process's arguments to every user). The file is removed once its code is spent, or by the code's timer. A file that cannot be removed then is kept in a list and tried again at every use of the store, and by the next timer. When the daemon starts, once it holds `daemon.lock`, it removes every `web/open-*.html` and nothing else in the folder.
3. **Session.** The shell page's `session.js` runs this itself as it loads, as the promise `ready`, and every request it makes waits for `ready` first. It reads the code from the fragment (never sent to a server or in a `Referer`), removes it from the address bar, and posts it to `/session` as the plain body. A code that is unknown, spent or out of date gets a bare 401, the same for all three. The daemon spends the code and answers with two values of 32 bytes each from `getrandom`: a session token, and a proof the page keeps and never sends. The page keeps both in `sessionStorage`, which is per tab and per origin, port included. `session.js` uses `fetch` in its default mode, never `mode: "same-origin"`, so the browser sends the true Origin.
4. **Every data request** carries `Authorization: Bearer <token>`. Without a live token an API route answers 401 with no body.

**The daemon proves itself.** `POST /alive` with a live token answers with the proof. Straight before it sends a secret (the tunnel key) or a file (an import), the page asks `/alive` and compares. A different answer, or none, is a failed request: the token is dropped, the fields are cleared and nothing is sent. A program that took the port has never seen the proof. What is left open is the daemon stopping between that answer and the next request; noted, not closed.

**A page whose daemon has gone.** On the first request that fails to connect or whose token answers 401, `session.js` drops its token, clears every field, stops sending, and says "brain stopped or restarted. Open it again from brain." It never retries with the old token.

**A page not opened from brain.** A page that loads with neither a code nor a session, or whose code `/session` refuses with a 401, drops any session the tab held, clears every field and says "Open this page from brain." as soon as it loads. The first line said stays; a later stop adds no second one.

**Opening the page.** The launcher asks the system for the default browser for `http`, never the default for `.html`, which can be an editor:

- Windows: `AssocQueryStringW` for the `http` scheme (`windows-sys` gains `Win32_UI_Shell`). An empty program name is "no program opens http addresses".
- macOS: `osascript -l JavaScript` asking `NSWorkspace` for the application that opens an `http:` URL, as `dialog.rs` runs `osascript`; then `open -a <application> <launch file>`.
- Linux: `xdg-settings get default-web-browser` names a desktop file; brain finds it in `applications/` under `$XDG_DATA_HOME`, then each of `$XDG_DATA_DIRS` (with their usual defaults), and runs `gio launch <full path> <launch file>`. If either program or the file is missing, that is "could not open your browser".

Tests replace the browser with `BRAIN_BROWSER`, read through `brain_platform::debug::var`, which gives none in a release build, and set by `fn confined`. The browser gets none of the caller's streams.

**Where the browser cannot read the launch file** (a snap or flatpak browser may not read the data folder). Only when `callers::at_terminal()` says a person is at a terminal does `brain open` wait: if the code is not spent within 60 seconds of the opener running, it asks for a fresh code and prints `http://127.0.0.1:<port>/<view>#c=<code>`, "good once, for the next minute". It names that wait on stderr before it starts: "Waiting for the page to load; if it does not within a minute, brain prints an address to open." A look at `spent` that gets no answer counts as not spent yet, since a daemon away for a moment (at an update) is back by the next; one that is really gone is said by the ask for a fresh code. Run by anything else (an agent's shell, an installer, the Start menu) it returns once the opener ran, as `open_view` does, and never sends `code`.

What `brain open` says, beyond the lines above: "brain's views are off: <why>"; "brain has no page named <view>"; outside a terminal, "brain asked your browser to open its <view> page. If none opened, run `brain open <view>` in a terminal."; at a terminal once the code is spent, "brain's <view> page is open in your browser."; and before the fallback's address, "Your browser did not load the page; perhaps it cannot read brain's folder. Open this address in it, good once, for the next minute:". A daemon it starts on macOS is said as `brain start` says it, on stderr; a start that fails is said with why, through `terminal()`, and then the not running line, at once. The agent's tool never gets the code, the address or the file's path. A program that fakes a terminal is still the user account.

**Sessions** live in the daemon's memory only and end when the daemon stops, after 8 hours unused, or, past 8 live sessions, oldest first.

**Why not a cookie:** browsers do not keep cookies apart by port, so one set by `127.0.0.1:<port>` goes to every server on `127.0.0.1`, and a cookie is what makes a forged form post count. **Why not a long lived token in a URL:** it ends up in history, bookmarks and command lines.

**Every request, before any route:**

- **Host** must be exactly `127.0.0.1:<port>`, else 421 with no body. This stops DNS rebinding.
- **Origin**, when sent, must be exactly `http://127.0.0.1:<port>`, else 403. `OPTIONS` is always 403 and no answer carries `Access-Control-Allow-*`. Tried in Chrome and Edge (the CI browser test); untried in Firefox and Safari.
- `/session` takes a launch code and nothing else; it is the only change without a session. `GET` never changes anything; every change is a `POST` with a session.
- Every answer carries `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store`.

The view files (the shell page, `session.js`, each view's HTML, CSS and JavaScript) carry no data and are served without a session, so a bookmarked page can say what to do. They are built into the binary (`include_bytes!`), plain files with no build step or packages, loading nothing from off the computer.

### What a press can and cannot do

A press is the user account asking, not proof of the person. It never stands in for a yes that needs a window today: sharing a folder, hours and recording a call still open their window (macOS today, Windows and Linux with PR 278). A view may show that such a question waits and offer a press that asks the daemon to open the window; the yes is given in the window. A press alone can do what a command run as the person can do alone: setup, connecting a tool, an import, and the fixes `brain status` names.

### The control endpoint

`brain_platform::ipc` takes an endpoint name, and the launcher uses its own, `control`, beside `infer`, so a model server restart never takes the launcher down. The `infer` endpoint keeps its name and wire format, so older and newer releases still talk over it. Each endpoint's server removes only its own socket, and the private `/tmp` folder only when it is empty; `ipc::clear` takes the endpoint name.

Messages, one JSON object each way:

- `{"views": null}`: `{"port": ...}` when views are on, or `{"off": "<why>"}`.
- `{"open": "<view>"}`: a code and its launch file; `{"port": ..., "file": "<path>", "id": "<code id>"}`, `{"off": "<why>"}`, or `{"unknown": "<view>"}` for a view that does not exist.
- `{"spent": "<code id>"}`: `{"spent": true}` for a code spent within the last 5 minutes, `{"spent": false}` for one unknown or that ran out unspent.
- `{"code": "<view>"}`: a fresh code with no file; `{"port": ..., "code": "<code>", "id": "<code id>"}`, or `off` or `unknown` as for `open`. Sent by `brain open` at a terminal only.

Every read on the control endpoint, the client's and the server's, has a 5 second deadline, set with `Stream::set_io_timeout` (task 1a). The server's half matters as well: without it one silent client holds the endpoint. On the server it is one deadline for a whole client, its message and the answer, not one per read, so a client that drips is cut off too. A control message is at most 4 KiB and a longer one is refused from its length before it is read. Dropping the endpoint tries for at most 10 seconds to end its thread, then lets it go with a line in the log, so a socket taken away never holds up an update.

Before task 3b sends anything over it, a Windows client checks that the pipe's owner is this user (task 1a). It also takes a pipe owned by the Administrators group or SYSTEM, since an older daemon run as administrator makes pipes owned by the group, and an administrator can read everything anyway.

An older daemon has no control endpoint. When the endpoint is not found or refuses the connection, `brain open` and `open_view` ask again for 2 seconds, whether `daemon.lock` is held or free: a new daemon looks the same for a moment at start, and one between two releases has its lock free for a moment. On macOS a free lock starts the daemon at once instead, and gives it 10 seconds. A daemon that gives no answer is then named in one place, from `daemon.lock` and from whether this call started it:

- `daemon.lock` free: "brain is not running; run `brain daemon`, then ask again".
- held, no endpoint, not started by this call: "brain is running an older release: restart brain".
- held, no endpoint, started by this call: "brain started but does not answer; its log is <path>", with the log `cli::start` returns.
- it took the connection and gave no answer: "brain is running but did not answer; ask again".

An endpoint that answers without what was asked for (an older daemon that does not know `open`) is the older release line, and is not restarted. A daemon that cannot bind its control endpoint logs why, and stops its web host too: nobody could learn its port. On Windows a pipe server removes its published name only while that name is still its own, so an old process that waits as the parent of the next release, and drops its server late, leaves the next daemon's name in place.

### Views that ship first

**1. Status.** What `brain status` says, as a page, read through one gather function that `brain status`, `--json` and `/api/status` share. Read only, asked every 5 seconds while the tab is visible, with one press per notice that has a fix (the action the matching command takes). New beyond `--json`, and added to it so they still agree: whether the plugin is written, which AI tools are connected, whether views are on and why not, "waiting for setup" and "waiting for your notes folder", and the ChatGPT tunnel line once PR 393 lands. Before setup it says brain is not set up and offers setup.

**2. Setup, connect and import, one flow.** Three steps, each with a skip. The step reached is kept in `web/setup-view.json`, not `setup.json`, which a released process rewrites without fields it does not know.

- *Setup.* The folders brain finds that look like notes, the one it would make, or a typed path (a browser cannot hand a page a folder's path). The press runs setup as `brain setup --auto` does, without starting or restarting the daemon, and shows the index building.
- *Connect.* Each AI tool brain finds (Claude Code, Claude Desktop, Codex, Gemini CLI, Antigravity, ChatGPT), what connecting does in one line, and a press that runs the same `connect` code. ChatGPT is PR 393's flow moved to the page: the plan question and a stop on any plan off the list, the two links only the browser can follow, the tunnel id, and the key in a password field. The key goes only after the daemon proved itself, is stored as PR 393 stores it, and is never sent back, logged or shown.
- *Import.* PR 392's guided screens, then the file, dropped or picked, after the daemon proved itself. The page streams it to `/api/import/upload` (4 GiB cap, refused up front when the disk lacks room); the daemon writes it to `web/uploads/` with `brain_platform::fs::write_user_only_from` (a reader to a user only file under a temporary name with a byte cap, renamed when complete), runs `import::provider::run`, and removes its copy when the import ends, done or failed. The person's own file is never touched.

This flow replaces the console offer PR 393 adds to `scripts/install.ps1`: the installer starts the daemon and runs `brain open setup` once, at a visible desktop (PR 278's check), when brain is not set up.

### How a later view plugs in

A view is one entry in the view table the binary passes to `brain::web`: a name, its files, and the routes it may call, each read or change, each with its body cap. A path not in the table is 404. Portal dashboard blocks come in this way: their code is copied into this repository and ships in the signed release, never fetched from the portal at run time; their data comes from the daemon's routes, and a block that needs portal data gets it through a route whose daemon side fetches it, under that feature's own consent and spec, so `connect-src 'self'` never widens. Extensions cannot add views.

### Windows first, then macOS and Linux

- **Windows.** Task 0 runs the daemon from logon with no console, through PR 393's `brain_platform::task`. The installer adds a Start menu entry, "brain", that runs `brain open`, and opens setup once.
- **macOS.** `brain open` loads the launchd agent, with or without a config. `brain.pkg`'s postinstall runs `brain open setup`, which returns once the opener ran (no terminal).
- **Linux.** No service. Task 9 has `brain open` start a detached `brain daemon` for the login; a user service is later work.

### Failure cases

- **Port.** The system picks a free port. If the bind fails at all, the daemon runs on without views and logs why; `brain status` and `brain open` name why views are off.
- **Daemon down.** `daemon.lock` is free. `brain open` and `open_view` start it where they can (macOS from task 3c, Windows from task 0, Linux from task 9), wait up to 10 seconds, and otherwise say the line "The control endpoint" gives: the not running line while the lock is free, or "brain started but does not answer; its log is <path>" once the daemon they started holds it. A page already open drops its session on its first failed request.
- **Older daemon.** As above: asked again for 2 seconds, then "restart brain".
- **Browser.** No default browser for `http`, or an opener that fails: "brain could not open your browser", with the reason. The page not loaded within 60 seconds: at a terminal, a fresh address is printed; elsewhere the call has already returned.
- **Stale or foreign server.** The port comes from the live daemon, and a page sends a secret or file only after the daemon proved itself. A program that takes the port between the daemon answering the launcher and the browser loading gets a code it cannot spend and could show a page of its own; that gap is milliseconds, noted, not closed.
- **Two users, one computer.** Each daemon has its own port, endpoint and sessions; a tab pointed at another user's port gets the view files and no data. A page left open after this user's daemon stopped sends nothing past its first failed request, and never a secret or a file without the proof.

### What a person must do themselves

- Approve the install (SmartScreen, Gatekeeper), and press through or skip setup, connect and import.
- Answer in the window, not the page, for sharing, hours and recording.
- For ChatGPT, the steps on OpenAI's and ChatGPT's own pages that PR 393 lists; request each export and wait for it.
- Open a view from brain, not a bookmark; where the browser cannot read the launch file, open the address `brain open` prints at a terminal.
- On Windows before task 0 and Linux before task 9, run `brain daemon` when brain says it is not running.

### Security review notes

Against `SECURITY.md`: "What brain sends" does not change. It gains "What brain listens on" (`127.0.0.1`, a system port, a session only from the private channel, the checks above). Update integrity now covers the views, which are in the signed binary. "Not done yet" gains: the parser is capped and tested but not fuzzed (hardening comes after the feature, principle 4), the Origin check is untried in Firefox and Safari, and the views have had no outside review.

Threat table, against `VISION.md`:

| Who | What they can do | What stops the rest |
|---|---|---|
| Another user of the computer | Connect to the port, fetch the view files, hold all 16 connections | No code: the control endpoint and launch file are this user's alone; loopback traffic needs administrator rights to read |
| A web site in the person's browser | Send a request to the port, learn brain is installed | Exact Host and Origin, no CORS, bearer header, `frame-ancestors 'none'` |
| Whoever takes the port after the daemon stops | Answer a page left open | The page stops at its first failure, and sends a secret or file only after `/alive` returns the proof |
| A browser extension with access to every site | Read the page | Not stopped; the docs say so |
| A program running as the person | Get a session | A press never answers a window's question; otherwise the same boundary as every file brain keeps |
| Text in a note, a room post, another brain's words | Try to run in a view | `textContent` only; a repo rule refuses `innerHTML` and its kin; CSP refuses inline script |
| A leaked launch code | Open one session | Once, 60 seconds, only in a user only file, a fragment or a terminal |
| A leaked session token | Read and change for up to 8 hours | One tab's `sessionStorage` only; ends with the daemon |

### Old releases

The host writes only new names (`web/`, including `web/setup-view.json`), which no released process reads. `setup.json` and the config gain nothing. The `infer` endpoint is unchanged. A released daemon has no control endpoint and is named as older.

### Rules, and the test that holds each

| Rule | Test |
|---|---|
| Listens on `127.0.0.1` alone | `the_web_host_listens_on_loopback_alone`; repo rule `no_listener_binds_anything_but_loopback` |
| Host exact; Origin exact; no preflight or CORS | `a_request_for_another_host_is_refused`, `a_request_from_another_origin_is_refused`, `a_preflight_is_refused` |
| No chunked body, no repeated Host, Origin or Content-Length, no control character left in a line | `a_chunked_body_is_refused`, `a_repeated_host_origin_or_length_is_refused`, `a_head_is_read_as_this_server_needs` |
| A drop that cannot end its thread lets it go; no control endpoint, no web host; a late pipe drop leaves the next name | `a_thread_that_does_not_end_is_let_go`, `with_no_control_endpoint_the_web_host_is_stopped_too`, `a_late_drop_leaves_the_next_servers_file` (Windows) |
| Checked from the headers, answered before the body | `a_refused_request_is_answered_before_its_body` |
| Time and size limits, per route caps, connection cap | `a_get_with_a_body_is_refused`, `a_request_past_the_header_cap_is_refused`, `a_slow_header_is_dropped`, `a_stalled_body_is_dropped`, `a_dripped_session_body_is_dropped`, `a_body_past_its_routes_cap_is_refused`, `a_slow_reader_is_dropped`, `connections_past_the_cap_are_refused` |
| Security headers on every answer; only tabled views; `GET` changes nothing | `every_answer_carries_the_security_headers`, `a_view_not_in_the_table_is_not_served`, `no_get_changes_anything` |
| No data without a live session; view files carry none | `an_api_request_without_a_session_gets_nothing`, `the_view_files_are_the_same_with_and_without_a_session` |
| A code works once, for 60 seconds, only from the control endpoint | `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute`, `a_code_ends_when_the_clock_goes_back`, `a_spent_code_is_still_said_to_be_spent_after_its_minute`, `a_launch_code_is_given_only_over_the_private_channel` |
| Launch files are user only, go once spent or unspent after a minute, and only they are cleared at start | `the_launch_file_is_this_users_alone_and_goes_once_used`, `an_unspent_launch_file_goes_with_no_other_request`, `a_launch_file_that_could_not_be_removed_is_tried_again`, `a_file_for_no_code_is_removed`, `a_launch_file_that_cannot_be_written_says_why_and_no_code`, `open_in_a_folder_that_is_not_utf8_says_why`, `every_view_is_served_where_its_launch_file_points`, `a_daemon_start_removes_old_launch_files_and_nothing_else`, `a_linked_launch_folder_is_not_cleared` |
| No secret on the browser's command line | `the_browser_is_opened_with_no_secret_in_its_arguments` |
| Session life | `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `an_unused_session_ends_when_the_clock_goes_back`, `a_ninth_session_ends_the_oldest` |
| The daemon proves itself; the page stops at the first failure | `alive_answers_the_proof_only_to_a_live_session`, `alive_answers_nothing_once_the_host_is_dropped`, `session_js_drops_its_token_on_a_failed_request`, `session_js_sends_no_secret_without_a_fresh_answer`, `session_js_sends_no_secret_when_the_answer_lacks_the_proof` |
| The page spends its code as it loads, and says why when it has no session | `session_js_spends_the_code_when_the_page_loads`, `session_js_a_request_made_while_the_code_is_spent_waits`, `session_js_drops_an_old_session_when_the_code_is_refused`, `session_js_keeps_the_session_across_a_reload`, `session_js_keeps_nothing_that_outlives_the_tab` |
| Endpoints by name; a Windows pipe of another owner is refused | `dropping_one_endpoint_leaves_the_other_in_a_deep_data_folder`, `a_pipe_read_gives_up_at_its_deadline`, `a_pipe_owner_is_taken_only_if_it_is_this_user_the_administrators_or_system`, `our_pipe_is_owned_by_this_user_and_taken` |
| Before setup, across folders and updates | `the_daemon_serves_views_before_setup`, `the_daemon_opens_the_notes_once_setup_writes_the_config`, `the_host_outlives_a_change_of_notes_folder`, `an_update_lets_go_of_the_lock_and_the_port_before_the_new_release_starts`, `the_daemon_makes_the_data_folder_private_before_setup`, `setup_beside_a_running_daemon_says_so`, `setup_beside_a_terminal_daemon_still_makes_the_login_item`, `start_loads_the_agent_without_a_config`, `a_second_daemon_leaves_the_firsts_views_alone`, `a_daemon_over_a_config_it_cannot_read_says_so_and_ends` |
| A host that cannot listen leaves the daemon running and says why | `the_daemon_runs_on_when_the_web_host_cannot_bind`, `brain_status_says_why_views_are_off` |
| Launch: daemon down, older daemon, page not loaded, not at a terminal, no view named | `brain_open_with_no_view_opens_status`, `brain_open_opens_setup_until_brain_is_set_up`, `brain_open_starts_the_daemon_or_says_it_cannot`, `brain_open_names_an_older_daemon`, `brain_open_prints_a_fresh_address_when_the_page_did_not_load`, `brain_open_outside_a_terminal_prints_no_address`, `brain_open_waits_through_a_failed_poll`, `brain_open_says_a_daemon_did_not_answer`, `brain_open_finds_a_daemon_that_is_just_starting`, `brain_open_waits_for_a_new_daemons_endpoint`, `brain_open_opens_the_daemon_it_started`, `brain_open_does_not_call_a_daemon_it_started_older`, `brain_open_says_why_views_are_off` |
| The agent's tool gets no code, address or path | `the_open_view_tool_returns_no_code_address_or_path` |
| Debug only stubs | repo rule `brain_browser_is_read_in_debug_builds_only` |
| Views write no markup, load nothing from off the computer, hold no dash or emoji | repo rules `views_write_no_html_from_data`, `views_load_nothing_from_off_the_computer`; `nothing_a_person_reads_holds_a_dash_or_an_emoji` widened to `crates/brain/web/`; `a_note_title_with_markup_shows_as_text` |
| The status view and `--json` agree; a real browser renders it | `the_status_view_says_what_brain_status_says`, `the_status_view_renders_in_a_real_browser` |
| The setup flow does what the commands do; a press never answers a window | `setup_in_the_view_writes_what_brain_setup_writes`, `setup_from_a_view_leaves_its_daemon_running`, `connect_in_the_view_runs_the_same_connect`, `a_skipped_step_resumes_where_it_was_left`, `a_view_cannot_answer_a_share_hours_or_record_question`, `a_key_typed_in_a_view_is_never_echoed_or_logged` |
| Uploads | `a_streamed_write_is_user_only_and_capped`, `an_upload_is_removed_when_its_import_ends`, `a_long_import_does_not_hold_a_save` |

How the tests hold it:

- Rust tests in `crates/brain/tests/it/web.rs` and `crates/brain-platform/tests/it/web.rs` start `brain::web` with a test view table and talk HTTP over a raw `TcpStream`. Before task 3b exists, the session check passed in is one that refuses, and a test route marked as `/session` is (1 KiB, within the header deadline).
- **Timing.** Code and session expiry read the clock `brain::web` is given; tests pass a test clock of their own that can be moved (60 seconds, 8 hours), since `FixedClock` cannot move behind a shared reference. A session's last use is set to the earlier of it and now before its age is read, so a clock set back gives it no extra time. The real time a code's timer waits is a value the store is given, so a test makes it short. The header, body, write and connection limits are a `Limits` value tests set in milliseconds. The launcher's waits read `BRAIN_OPEN_WAIT_MS`, debug builds only. A host that cannot bind is forced by `BRAIN_TEST_NO_LISTEN`, debug builds only.
- **`the_browser_is_opened_with_no_secret_in_its_arguments`** reads the code from the launch file and asserts no argument the `BRAIN_BROWSER` stub recorded contains it, or the address with it.
- **`a_launch_code_is_given_only_over_the_private_channel`** opens one session with one code, so the host's count of codes made is one. After a request to every tabled route and `/session`, each with and without that session, it is still one. After one more `open` message it is two.
- **`an_update_lets_go_of_the_lock_and_the_port_before_the_new_release_starts`** is in `daemon.rs`'s own test module. `run()` ends in one function that takes the host, the control endpoint and the lock by value, lets go of them in that order, then calls the starter it is given. `run()` passes `process::replace`. The test passes a starter that checks, when it is called, that `daemon.lock` is free, the port refuses and the endpoint is gone. It runs on all three systems, with no real install.
- **`setup_beside_a_running_daemon_says_so`** runs `brain setup --auto`, and in a second home `brain init`, beside a daemon that waits for a config, where setup cannot start the daemon. It asserts the output says once that a brain is already running, and neither "run `brain daemon`" nor any restart, and that the daemon is the same process and goes on to a pass. **`setup_again_beside_a_daemon_run_by_hand_says_it_runs_once`** does the same for setup and init again beside a daemon run by hand, and **`setup_again_with_no_daemon_says_how_to_run_one`** asserts the `brain daemon` hint once and nothing of a running brain. **`setup_beside_a_terminal_daemon_still_makes_the_login_item`**, on macOS, runs both from a copy of the built program in the install folder beside such a daemon and asserts the `launchctl` stub sees `bootstrap`.
- **`the_default_browser_for_http_is_found`**, on Linux, plants a data folder and a stub `xdg-settings`.
- **Repo rules** each plant bad text in memory (a `0.0.0.0` bind, a bare read of `BRAIN_BROWSER`, an `innerHTML`, a script from `https://`), as the other scans in `source.rs` do, and assert it is found; each live rule asserts it read at least one file. `brain_browser_is_read_in_debug_builds_only` requires each of `BRAIN_BROWSER`, `BRAIN_OPEN_WAIT_MS` and `BRAIN_TEST_NO_LISTEN` in `crates/*/src` to stand only as the argument of `brain_platform::debug::var`, whose own body holds the `cfg!(debug_assertions)`. The scan fails when it did not read `crates/brain-platform/src/debug.rs`. `views_write_no_html_from_data` compares without case on both sides, so `SRCDOC` is found as `srcdoc`. `no_listener_binds_anything_but_loopback` requires the text right after each `bind(` to name `127.0.0.1`, and refuses socket aliases and sockets built by hand.
- **`session.js`** is tested with Node's built in test runner (`node --test`, no packages), with `fetch` replaced: `scripts/web-views.test.mjs`, run by CI's `scripts` job.
- The real browser test runs the hosted runners' headless Chrome or Edge with `--dump-dom` on a launch file, on all three systems.

## Not in this spec

A desktop app, tray icon or native window; reaching the views from another computer or a phone; the portal blocks themselves; a Linux user service; fuzzing the parser.

## Open

1. **Hand written HTTP or a server crate?** Taken: hand written. If the parser passes 400 lines, revisit before adding to it.
2. **The console flash on Windows.** `brain.exe` is a console program. Taken: the Start menu entry starts it minimised; a windowless launcher is later work.
3. **Should the daemon open setup by itself?** Taken: no (principle 2). The installer opens it once, and the agent's setup offer gains "or open setup in your browser", calling `open_view`.
4. **PR 393's console question.** Taken: PR 393 lands as it is; task 7 replaces the question.
5. **Testing `session.js`.** Taken: Node's built in runner, no packages.
6. **Linux before a user service.** Taken: `brain open` starts a detached daemon for the login (task 9).

## Tasks

At most 800 lines of source each, JavaScript and HTML included, tests not counted. Each test fails on `origin/main` at `105ee05f` because what it calls does not exist yet, and each task's PR shows that on its parent. Tasks 1a to 3c go up together instead, on PR 395 beside this spec, as one merge of their branches with each task's commits kept: they had only run on Linux, and each push costs one turn on the shared Mac, so one first run on macOS and Windows tests them all. Tasks 1a to 4 wait on no open PR: 1a copies PR 393's user only helpers, and whichever of 1a and PR 393 merges second drops its copy. Task 0 can land any time before task 7; tasks 1a to 4 do not wait for it.

| # | Task | Lines | Depends on | Tests that fail on the old code |
|---|---|---|---|---|
| 0 | The daemon from logon on Windows with no console, through `brain_platform::task`; `brain start` and `brain stop` on Windows | 350 | PR 393 | `start_on_windows_registers_the_logon_task`, `the_logon_task_runs_the_daemon_with_no_window` |
| 1a | `brain_platform::fs` user only helpers copied from PR 393; `ipc` endpoint names, each removing only its own socket and an empty private folder, `clear` by name, the Windows read deadline, and the Windows pipe owner check | 350 | none | `dropping_one_endpoint_leaves_the_other_in_a_deep_data_folder`, `a_user_only_file_and_its_folder_are_this_users_alone`, `a_pipe_read_gives_up_at_its_deadline`, `a_pipe_owner_is_taken_only_if_it_is_this_user_the_administrators_or_system`, `our_pipe_is_owned_by_this_user_and_taken` |
| 1b | `brain_platform::web::listen`; `brain_platform::browser` on the three systems, with `BRAIN_BROWSER` | 400 | 1a | `the_web_host_listens_on_loopback_alone`, `the_default_browser_for_http_is_found`; repo rules `no_listener_binds_anything_but_loopback` and `brain_browser_is_read_in_debug_builds_only` with their planted files |
| 2 | `brain::web` in the library: parser, every limit, Host and Origin, headers, the view table with per route caps, embedded files, the session check as an argument | 730 | 1b | `a_get_with_a_body_is_refused`, `a_request_for_another_host_is_refused`, `a_request_from_another_origin_is_refused`, `a_preflight_is_refused`, `a_chunked_body_is_refused`, `a_repeated_host_or_length_is_refused`, `a_refused_request_is_answered_before_its_body`, `a_request_past_the_header_cap_is_refused`, `a_slow_header_is_dropped`, `a_stalled_body_is_dropped`, `a_dripped_session_body_is_dropped`, `a_body_past_its_routes_cap_is_refused`, `a_slow_reader_is_dropped`, `connections_past_the_cap_are_refused`, `every_answer_carries_the_security_headers`, `a_view_not_in_the_table_is_not_served`, `no_get_changes_anything` |
| 3a | The daemon before setup: `run()` makes the data folder private, takes `daemon.lock`, starts the host and control endpoint once, waits for a config, and lets all go before an update; `cli::start` without a config; `setup` and `init` beside a running daemon; the shell page, with no script, as the one entry in the view table, named `status` (task 4 fills it), its file in `crates/brain/web/`; the control endpoint with `views` only; "views: off" in `brain status` | 600 | 2 | `the_daemon_serves_views_before_setup` (asks `views` for the port and fetches the shell page with no config: 200), `the_daemon_opens_the_notes_once_setup_writes_the_config`, `the_host_outlives_a_change_of_notes_folder`, `an_update_lets_go_of_the_lock_and_the_port_before_the_new_release_starts`, `the_daemon_makes_the_data_folder_private_before_setup`, `setup_beside_a_running_daemon_says_so`, `setup_beside_a_terminal_daemon_still_makes_the_login_item`, `start_loads_the_agent_without_a_config`, `the_daemon_runs_on_when_the_web_host_cannot_bind`, `the_daemon_runs_on_when_the_control_endpoint_cannot_bind`, `brain_status_says_why_views_are_off`, `a_second_daemon_leaves_the_firsts_views_alone`, `a_daemon_over_a_config_it_cannot_read_says_so_and_ends`, `a_silent_control_client_holds_up_neither_the_next_nor_an_update`, `a_dripping_control_client_is_cut_off`, `an_update_goes_on_when_the_endpoint_is_gone`; repo rules `views_write_no_html_from_data`, `views_load_nothing_from_off_the_computer` with their planted files; the dash and emoji scan widened |
| 3b | Sessions: codes, tokens and proofs from `getrandom`, the launch file and its clean up at start, `/session`, `/alive`, the bearer check, `session.js`; the `open`, `spent` and `code` messages | 500 | 3a | `an_api_request_without_a_session_gets_nothing`, `the_view_files_are_the_same_with_and_without_a_session`, `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute`, `a_launch_code_is_given_only_over_the_private_channel`, `the_launch_file_is_this_users_alone_and_goes_once_used`, `a_daemon_start_removes_old_launch_files_and_nothing_else`, `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `a_ninth_session_ends_the_oldest`, `alive_answers_the_proof_only_to_a_live_session`, `session_js_drops_its_token_on_a_failed_request`, `session_js_sends_no_secret_without_a_fresh_answer`, `session_js_sends_no_secret_when_the_answer_lacks_the_proof`; round 2: `a_spent_code_is_still_said_to_be_spent_after_its_minute`, `an_unspent_launch_file_goes_with_no_other_request`, `a_code_ends_when_the_clock_goes_back`, `an_unused_session_ends_when_the_clock_goes_back`, `a_launch_file_that_could_not_be_removed_is_tried_again`, `a_file_for_no_code_is_removed`, `alive_answers_nothing_once_the_host_is_dropped`, `a_launch_file_that_cannot_be_written_says_why_and_no_code`, `open_in_a_folder_that_is_not_utf8_says_why`, `a_linked_launch_folder_is_not_cleared`, `every_view_is_served_where_its_launch_file_points`, `session_js_spends_the_code_when_the_page_loads`, `session_js_a_request_made_while_the_code_is_spent_waits`, `session_js_drops_an_old_session_when_the_code_is_refused`, `session_js_keeps_the_session_across_a_reload`, `session_js_keeps_nothing_that_outlives_the_tab` |
| 3c | `brain open`: the browser with the launch file, the waits, the terminal only fallback, the older daemon line, and starting a down daemon on macOS only; on Windows and Linux "brain is not running; run `brain daemon`, then ask again" until tasks 0 and 9; the shell page's sentence that `brain open` opens it again; a daemon waiting for setup looks for an update once a day and hands over as after `serve()` | 300 | 3b | `the_browser_is_opened_with_no_secret_in_its_arguments`, `a_waiting_daemon_takes_an_update`, `brain_open_starts_the_daemon_or_says_it_cannot` (the start on macOS, the line elsewhere), `brain_open_names_an_older_daemon`, `brain_open_prints_a_fresh_address_when_the_page_did_not_load`, `brain_open_outside_a_terminal_prints_no_address`, `brain_open_with_no_view_opens_status`; round 2: `brain_open_waits_through_a_failed_poll`, `brain_open_says_a_daemon_did_not_answer`, `brain_open_finds_a_daemon_that_is_just_starting`, `brain_open_does_not_call_a_daemon_it_started_older`, `brain_open_opens_the_daemon_it_started`, `brain_open_waits_for_a_new_daemons_endpoint`, `brain_open_says_why_views_are_off`, `a_failed_start_is_said_with_no_control_characters`, `a_waiting_daemon_looks_for_an_update_once` |
| 4 | The status view, the gather function and its new lines, the `open_view` tool (it returns once the opener ran, saying the page was asked for and that if none opened, `brain open <view>` in a terminal opens it), the real browser test in CI (`scripts/web-views.test.py`) | 600 | 3c | `the_status_view_says_what_brain_status_says`, `the_open_view_tool_returns_no_code_address_or_path`, `a_note_title_with_markup_shows_as_text`, `the_status_view_renders_in_a_real_browser` |
| 5 | The setup and connect steps, as "Views that ship first" says; from then on a daemon's look for an update waits while a launch code or a session is live, since a person may be part way through setup in that page (its first look stays at once) | 750 | 4, PR 393 | `an_update_waits_while_a_code_or_a_session_is_live`, `setup_in_the_view_writes_what_brain_setup_writes`, `setup_from_a_view_leaves_its_daemon_running`, `connect_in_the_view_runs_the_same_connect`, `a_key_typed_in_a_view_is_never_echoed_or_logged`, `a_skipped_step_resumes_where_it_was_left`, `a_view_cannot_answer_a_share_hours_or_record_question`, `brain_open_opens_setup_until_brain_is_set_up` |
| 6 | The import step, with `write_user_only_from` | 550 | 5, PR 392 | `a_streamed_write_is_user_only_and_capped`, `an_upload_is_removed_when_its_import_ends`, `a_long_import_does_not_hold_a_save` |
| 7 | Windows install, the Start menu entry, and the docs: `docs/install.md`, `SECURITY.md`, `ARCHITECTURE.md`, the other AI tools spec's listener lines | 250 | 0, 5, PR 393, PR 278 | `install_opens_setup_instead_of_asking_at_the_console` (`install.test.ps1`) |
| 8 | macOS postinstall opens setup; the browser and launch tests on the macOS runner | 120 | 5 | `postinstall_opens_setup` (`postinstall.test.sh`) |
| 9 | Linux: `brain open` starts a detached daemon for the login, which runs until logout or `brain stop` | 150 | 3c | `brain_open_on_linux_starts_a_daemon_for_the_login` |
