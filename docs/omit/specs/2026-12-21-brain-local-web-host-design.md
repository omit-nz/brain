# Local web host: the daemon serves brain's views on this computer

Status: design, not built. 21 December 2026. Written against `origin/main` at `4d43e414`, with open PRs 392 (guided import) and 393 (`brain connect chatgpt`) read as they stood that day.

Slice 3 of the background app plan: brain ships no desktop app. It runs as a background app, and what a person sees of it is a set of local web views in their own browser. The goal is brain fully self serve from those views, with what supports them. This slice is the host: where the views are served, who may see them, the first views, and how later ones plug in.

## Why

A person on Windows today meets brain through a PowerShell line, a console question at the end of the installer (PR 393) and commands. The yes or no window that principle 3 relies on opens on macOS only (`brain_platform::dialog::supported`), so on Windows there is no window at all. A browser is on every computer brain runs on, and a page can do what a console cannot: show what brain is doing, walk a person through setup, connect and import in one place, and take a file by drag and drop.

A page in a browser is also the easiest thing on a computer to reach by mistake: by another program, another user of the computer, or a web site the person has open. This spec is mostly about that.

## Vision

- Serves 3 (no commands for the person). On Windows, where no system window opens yet, a view is the window: the installer opens setup, the Start menu entry and the agent's `open_view` tool open status, and every step is a press, not a command. The commands stay for power users and tests.
- Serves 2 (never in the way). The host runs on threads of its own in the daemon, holds no lock on a request's path that a save or a hook waits on, and opens a browser tab only at the end of an install or when the person or their agent asks. If it cannot listen, the daemon runs on without it.
- Serves 5 (local first). The host listens on loopback only, loads nothing from off the computer, and sends nothing anywhere. Every view's code ships inside the signed release.
- Serves 6 (consent comes first). A view changes nothing on a page load; every change is a press. Note text, room posts and anything another brain wrote is shown as text, never run or rendered as markup.
- Serves 1 (joins what the person already uses). The views run in the person's own browser, and setup points brain at the notes folder they already keep before it offers to make one.
- Serves 8 (say only what a release does). Docs and the views say "from the next release" until the release that carries them.
- Bends 3 slightly, in one place: a view the person opens outside brain's own launch (a bookmark, a typed address) shows no data and says to open it from brain, because a browser alone is not proof of who is at the keyboard. Opening from brain is a press, not a command.

## What exists (read on origin/main at 4d43e414)

- The daemon (`crates/brain/src/daemon.rs`) holds `writer.lock`, watches the vault and runs the inference server on a private channel (`brain_platform::ipc`): a `0600` Unix socket in the data folder, or on Windows a named pipe with a random name, `PIPE_REJECT_REMOTE_CLIENTS` and an access list of the current user alone, its name published in a user only file. Messages are length framed and capped at 5 MiB.
- `brain status` (`cli.rs`, `fn status`) gathers the daemon, index, plugin, notices and counts, and prints them or, with `--json`, writes them as JSON.
- `brain_platform::dialog` opens the one yes or no window, macOS only. PR 347 adds PowerShell and zenity windows for typed answers, not yet the yes or no.
- `brain_platform::service` runs the daemon as a launchd agent on macOS; on Windows and Linux the daemon runs by hand. PR 393 adds `brain_platform::task`, a per user logon task on Windows, used for the ChatGPT tunnel.
- The status page this slice seeds from is `tunnel-client`'s, as `scripts/chatgpt-tunnel.ps1` (PR 229) sets it up: the page has no sign in, so on port 8080 any program or user on the computer can read it and change its log level. The script moves it onto a Unix socket in a folder locked to the user, and the docs then have to say it "has no page to open in a browser". Both halves are the lesson: a page with no sign in must not sit on a port, and a page on a socket is no page for a person.
- PR 393 ends `scripts/install.ps1` with a console question, "connect ChatGPT now?", asked only at a console. PR 392 ends `brain setup` in a guided import that asks for export files by path at a terminal.
- `crates/brain-repo-rules` refuses an HTTP client crate (`reqwest`, `hyper` and six more) outside the usage report.

## Design

### What hosts it

The existing daemon. No new process, no service of its own, no window. The daemon already runs from login on macOS and is the one process that holds the writer lock, so a view that changes something calls the same code a command would, in the process that is allowed to write.

The host is a listener and a small pool of request threads inside the daemon (`crates/brain/src/web/`), started after the daemon takes `writer.lock` and stopped when it stops. A request never holds `writer.lock` or `daemon.lock` itself: a view that changes something goes through the same function the command uses (`setup`, `connect`, `import::provider::run`), which takes the locks it always took. Work longer than a second (an import, a first index) answers at once with a job and the page asks for its progress, so no request thread waits on a long lock and the vault watch never waits on a request.

It is a hand written HTTP/1.1 server over `std::net`, not a framework. The repo rule that bars `hyper` outside the usage report stays as it is, a framework would bring a large dependency tree into the process that holds the person's notes, and the server needs very little: `GET` and `POST`, one request a connection, fixed routes, fixed caps. Its caps hold from the first commit: 16 KiB of request line and headers, 1 MiB of body (an upload has its own cap, below), 10 seconds to send a request, 16 connections at once, `Connection: close` on every answer.

### Bind address: 127.0.0.1, a port the system picks

The host binds `127.0.0.1` and port 0, so the operating system gives it a free port each time the daemon starts. It never binds `0.0.0.0`, `::` or a named interface, and it drops any connection whose peer address is not `127.0.0.1` (a second check, in case a later change widens the bind).

Why loopback only: a view shows a person's notes, mail and history and can change them. Nothing outside the computer has any business reaching it, and loopback is the one address no other machine can reach and no firewall rule can open. Binding loopback also means Windows asks no firewall question, which it does for a program that listens on a network interface.

Why `127.0.0.1` and not `localhost`: `localhost` can resolve to `::1` or, on a badly set up computer, to something else, and the Host check below is exact. Why IPv4 only: one address is one check, and every supported system has `127.0.0.1`.

Why no fixed port: a fixed port can be taken, by another program or by another user's brain on the same computer, and a bookmark to it would carry no session anyway (below). The port is told to the launcher over the private channel each time, never read from a file a stale daemon left.

### Who is at the keyboard

A browser on the same computer is not proof of the person. Another Windows or macOS user of the computer can connect to any loopback port. A web site open in the person's own browser can send requests to `127.0.0.1` (a form post, or a page whose name it points at `127.0.0.1` once loaded, which is DNS rebinding). A program the person runs can too, but a program running as the person can already read their notes folder, so that is the same boundary as every file brain keeps, and out of this spec's reach.

What does prove the person is the private channel brain already has: on Unix a socket file only this user can open, on Windows a named pipe whose access list holds this user alone and refuses remote clients. Only a process running as this user can talk to the daemon there. A browser cannot speak to a Unix socket or a named pipe, which is why `tunnel-client`'s page on a socket was no page at all. So the design joins the two: the private channel proves the user, and a one time code carries that proof into the browser.

1. **Launch.** Something running as the person asks the daemon, over the private channel, to open a view: `brain open <view>`, the agent's `open_view` tool (from `brain mcp`, which runs as the person), the Start menu entry (which runs `brain open`), or the installer. The daemon makes a launch code (32 random bytes), good once and for 60 seconds, and answers with the port.
2. **Launch file.** The daemon writes `web/open-<random>.html` in the data folder, readable by this user alone (`brain_platform::fs`'s user only write: `0600`, or one protected rule for the user's SID). It holds one line: a refresh to `http://127.0.0.1:<port>/<view>#c=<code>`. The browser is started with the path of that file. So the code is in no command line: another user's `ps` (Linux shows every process's arguments) sees a file name it cannot open. The file is removed once its code is used, or after 60 seconds, and the folder is emptied when the daemon starts.
3. **Session.** The view's script reads the code from the URL fragment (which a browser never sends to a server or in a `Referer`), removes it from the address bar, and posts it to `/session`. The daemon answers with a session token (32 random bytes) and spends the code. The page keeps the token in `sessionStorage`, which a browser keeps per tab and per origin, port included.
4. **Every data request** carries `Authorization: Bearer <token>`. Without a live token an API route answers 401 with no body.

Sessions live in the daemon's memory only. They end when the daemon stops, after 8 hours unused, and past 8 live sessions the oldest ends. A restarted daemon has none, and a page left open says "brain restarted. Open it again from brain." and shows nothing it held.

Why not a cookie: browsers do not keep cookies apart by port, so a cookie set by `127.0.0.1:<port>` is sent to every other server on `127.0.0.1`, including another user's or any development server the person runs. A cookie is also what makes a forged form post from a web site count. A header the page's own script adds is sent only by that page, and a web site cannot add it to a request to another origin without a preflight the host refuses.

Why not a per start token in a file the browser reads, or a token in the URL itself: a long lived token in a URL ends up in history, in a bookmark and in a command line. The launch code is short lived, single use and only ever in a user only file and a fragment.

Every request, before any route:

- **Host** must be exactly `127.0.0.1:<port>`, or the answer is 421 with no body. This is what stops DNS rebinding: a rebound page sends its own name as Host.
- **Origin**, when the browser sends one, must be exactly `http://127.0.0.1:<port>`, or 403. `OPTIONS` is always 403, and no answer carries an `Access-Control-Allow-*` header, so no other origin can read an answer or send the bearer header.
- `/session` takes a launch code and nothing else. It is the only route that changes state without a session.
- `GET` never changes anything. Every change is a `POST` with a session.
- Every answer carries `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and `Cache-Control: no-store`.

The view files (HTML, CSS, JavaScript) carry no data and are served without a session, so a page opened from a bookmark can say what to do. They are built into the binary (`include_bytes!`), so the release signature covers them and nothing on disk can swap them. They are plain files with no build step and no packages, and they load nothing from off the computer.

### Views that ship first

**1. Status.** What `brain status --json` says, as a page: the daemon, the index (built, building and how far), the plugin and the tools connected, the notes folder and counts, notices waiting, and the ChatGPT tunnel line once PR 393 lands. It is read only, asks the daemon every 5 seconds while the tab is visible, and has one button per notice that has a fix (each the same action the matching command takes, behind a press). It reads through one function that `brain status` also prints from, so the two never disagree. The seed is `tunnel-client`'s status page: what a page about a running thing should show, on a footing only this user can reach.

**2. Setup, connect and import, one flow.** Three steps on one page, each with a skip, and the place reached kept in `setup.json`, so closing the tab and opening it later picks up where it was.

- *Setup.* The notes folder: the folders brain finds that look like notes (what `brain setup` already looks for), the one it would make, or a path typed in. A browser cannot hand a page a folder's path, so there is no folder picker. The press runs `setup` as `brain setup --auto` does, and the page shows the index building.
- *Connect.* Each AI tool brain finds on the computer (Claude Code, Claude Desktop, Codex, Gemini CLI, Antigravity, ChatGPT), with what connecting does in one line and a Connect press that runs the same `connect` code. ChatGPT is PR 393's flow moved from the console to the page: the plan question first and a stop on any plan off the list, the two links only the person's browser can follow, then the tunnel id and the key in a password field. The key goes to the daemon in a `POST` body over loopback, is stored as PR 393 stores it, and is never sent back, logged or shown again.
- *Import.* PR 392's guided screens: where to request each export, then the file. The person drops the export onto the page or picks it; the page streams it to `/api/import/upload` (its own cap: 4 GiB, `Content-Length` required, refused up front when the disk lacks room), the daemon writes it to `web/uploads/` (user only), runs `import::provider::run` on it, and removes its copy when the import ends, done or failed. The person's own export file is never touched.

This flow replaces the console offer PR 393 adds to `scripts/install.ps1`: the installer starts the daemon and runs `brain open setup`, once, when a person is at a visible desktop (the window station check from PR 347), and not when brain is already set up. A terminal `brain setup` and PR 392's terminal guided import stay for power users and tests.

### How a later view plugs in

A view is one entry in a table in `crates/brain/src/web/views.rs`: a name (its path), its files, and the API routes it may call, each marked read or change. The host serves only what the table names; a path not in it is 404. Adding a view is adding an entry, its files and its routes, with no change to the host, the session or the checks.

Dashboard blocks from the omit portal come in this way. A block's code is copied into brain's repository and ships inside the signed release, like every other view; it is never fetched from the portal when the page runs, because a page that loads code from a server can be changed by that server after the person said yes to it. Its data comes from the daemon's routes. A block that needs something from the portal (a team's numbers) gets it through a route whose daemon side does the fetch, under that feature's own consent and its own spec, so the page's `connect-src 'self'` never widens. Extensions (`plugins/<name>/`) cannot add views in this slice.

### Windows first, then macOS and Linux

The order follows the gap: Windows is where no window opens today.

- **Windows.** The daemon must run from logon with no console window. This spec assumes the slice before it does that, with PR 393's `brain_platform::task`; if it has not merged when task 1 starts, task 0 below does it. The browser is opened with `ShellExecuteW` on the launch file, which starts the default browser. The installer adds a Start menu entry, "brain", that runs `brain open` (status, or setup while brain is not set up), and opens setup once at the end of an install.
- **macOS.** The daemon already runs from login as a launchd agent. `/usr/bin/open` opens the launch file. `brain.pkg`'s postinstall runs `brain open setup` instead of leaving the person to run `brain setup`. The yes or no window stays as it is for the questions it asks today.
- **Linux.** `xdg-open` opens the launch file. The daemon still runs by hand until a later slice gives it a user service; while it is down, `brain open` says so (below).

### Failure cases

- **Port taken.** The host asks the system for a free port, so no other program can hold its port first. If binding fails at all (no loopback, a security product refusing the bind, every port in use), the daemon runs on without views and says why once in its log. `brain status` and the agent's `status` tool name it: "views: off: <reason>". `brain open` says the same in one line and names `brain status` as what still works. Nothing else in the daemon waits or stops.
- **Daemon down.** `brain open` and `open_view` cannot reach the private channel. Where the daemon runs as a service (macOS, and Windows once the logon task exists) they start it and wait up to 10 seconds; otherwise, and if it is still not up, they say "brain is not running" and how to start it here. A page already open whose requests fail says "brain is not running" and tries again every 5 seconds; when the daemon is back its session is gone, so it says to open it again from brain.
- **Browser blocked or missing.** No default browser, an opener that fails, or a browser policy that will not follow a `file:` page to `127.0.0.1`. The launcher waits up to 60 seconds for the code to be spent. If the opener failed it says "brain could not open your browser" with the reason. If the opener ran but the code was never spent it says "your browser did not open brain's page" and gives the launch file's path to open by hand, which is safe to show the person in their own terminal and only works for the rest of the minute. The agent's tool returns the same words, so the agent can tell the person.
- **Stale or foreign server.** The port comes from the live daemon over the private channel, so the launcher never sends a code to a port a dead daemon used. If the daemon dies between answering and the browser loading the page, and another program takes that port in that moment, that program gets a code it cannot spend anywhere and could show a page of its own. That gap is milliseconds and needs a program already watching for it; it is noted, not closed.
- **Two users, one computer.** Each user's daemon has its own port, private channel and sessions. A tab pointed at another user's port gets the view files and no data.

### What a person must do themselves

- Approve the install (Windows SmartScreen, macOS Gatekeeper), as today.
- Press through setup, connect and import, or skip them.
- For ChatGPT, still do on OpenAI's and ChatGPT's own pages what PR 393 lists: make the tunnel and a restricted key, add the custom server in ChatGPT, paste the custom instructions. The connect step links to each and says which comes back to the page.
- Request each export from ChatGPT, Claude or Gemini and wait for it to arrive; brain cannot do that for them.
- On Linux, start the daemon by hand until the user service slice.
- Open a view from brain (Start menu, the agent, `brain open`), not from a bookmark. A bookmark opens a page that says this.

### Security review notes

Against `SECURITY.md`:

- **What brain sends** does not change: the host sends nothing off the computer and adds no outbound host. `SECURITY.md` gains a "What brain listens on" section: `127.0.0.1`, a port the system picks, a session only from brain's private channel, and the checks above.
- **Integrity of every update** now covers the views: their files are in the signed binary, never on disk or fetched.
- **Not done yet** gains two lines: the HTTP parser has caps and tests but is not yet fuzzed (principle 4 puts hardening after the feature is complete; a fuzz target comes with the hardening pass), and the views have not had an outside review.

Against `VISION.md`, what each threat meets:

| Who | What they can do | What stops the rest |
|---|---|---|
| Another user of the computer | Connect to the port, fetch the view files | No launch code: the private channel and the launch file are this user's alone; loopback traffic needs administrator rights to read |
| A web site in the person's browser | Send a request to the port, learn that brain is installed | Host check (rebinding), Origin check, no CORS, bearer header (no cookie to ride), `frame-ancestors 'none'` |
| A browser extension with access to every site | Read the page, like any page | Not stopped. The docs say so, as they would for any web app |
| A program running as the person | Everything, through the notes folder | Out of scope, the same boundary as every file brain keeps |
| Text in a note, a room post, another brain's words | Try to run as code in a view | Views set `textContent` only; a repo rule refuses `innerHTML` and its kin in view files; CSP refuses inline script |
| A leaked launch code | Open one session | Good once, for 60 seconds, only in a user only file and a fragment |
| A leaked session token | Read and change for up to 8 hours | Only in one tab's `sessionStorage`, never in a URL, a cookie or a log; ends when the daemon stops |

A secret typed into a view (the tunnel key) is held to PR 393's rules: user only file, in no command line, log, status or answer.

### Old releases

The host writes only new names in the data folder (`web/`), which no released daemon reads. The setup flow keeps its step in `setup.json` with the fields that file already has, with the meanings they already have, so a released daemon or hook reading it mid flow sees what `brain setup` would have left. No config key is added.

### Rules, and the test that holds each

| Rule | Test |
|---|---|
| Listens on `127.0.0.1` alone, drops any other peer | `the_web_host_listens_on_loopback_alone`; repo rule `no_listener_binds_anything_but_loopback` |
| Host must be `127.0.0.1:<port>` | `a_request_for_another_host_is_refused` |
| Origin must be the host's own; no preflight, no CORS | `a_request_from_another_origin_is_refused`, `a_preflight_is_refused` |
| An API route without a live session gets 401 and nothing else | `an_api_request_without_a_session_gets_nothing` |
| View files carry no data | `the_view_files_are_the_same_with_and_without_a_session` |
| A launch code works once, for 60 seconds | `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute` |
| A launch code comes only over the private channel | `a_launch_code_is_given_only_over_the_private_channel` |
| The launch file is this user's alone and goes once used | `the_launch_file_is_this_users_alone_and_goes_once_used` |
| No secret is in the browser's command line | `the_browser_is_opened_with_no_secret_in_its_arguments` |
| Sessions end with the daemon, after 8 hours unused, past 8 | `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `a_ninth_session_ends_the_oldest` |
| `GET` changes nothing | `no_get_changes_anything` |
| Every answer carries the security headers | `every_answer_carries_the_security_headers` |
| Requests past the caps are refused; slow clients dropped | `a_request_past_the_caps_is_refused`, `a_slow_client_is_dropped`, `connections_past_the_cap_are_refused` |
| Only views in the table are served | `a_view_not_in_the_table_is_not_served` |
| Views write no markup from data | repo rule `views_write_no_html_from_data`; browser test `a_note_title_with_markup_shows_as_text` |
| Views load nothing from off the computer | repo rule `views_load_nothing_from_off_the_computer` |
| A host that cannot listen leaves the daemon running and says why | `the_daemon_runs_on_when_the_web_host_cannot_bind`, `brain_status_says_why_views_are_off` |
| A request never holds the watch | `a_long_import_does_not_hold_a_save` |
| Launch with the daemon down, or the browser not taking the page | `brain_open_starts_the_daemon_or_says_it_cannot`, `brain_open_says_when_the_browser_did_not_take_the_page` |
| Status view and `brain status --json` agree | `the_status_view_says_what_brain_status_says` |
| Setup, connect and import in the view do what the commands do | `setup_in_the_view_writes_what_brain_setup_writes`, `connect_in_the_view_runs_the_same_connect`, `a_skipped_step_resumes_where_it_was_left` |
| A key typed in a view is never echoed or logged | `a_key_typed_in_a_view_is_never_echoed_or_logged` |
| An upload is removed when its import ends | `an_upload_is_removed_when_its_import_ends` |
| The installer opens setup instead of asking at the console | `install_opens_setup_instead_of_asking_at_the_console` (`install.test.ps1`) |
| The agent can open a view | `the_open_view_tool_opens_a_view` |
| A real browser renders the status view from a launch | `the_status_view_renders_in_a_real_browser` (`scripts/web-views.test.py`) |

The Rust tests are in `crates/brain/tests/it/web.rs` and `crates/brain-platform/tests/it/web.rs`, and talk HTTP over a raw `TcpStream` so no HTTP client crate is needed. The browser is stubbed by `BRAIN_BROWSER` (as `BRAIN_LAUNCHCTL` stubs `launchctl`), which records its arguments. The one real browser test runs the headless Chrome or Edge that GitHub's hosted runners carry, on all three systems, with `--dump-dom` on a launch file, and checks the rendered status.

## Not in this slice

- A desktop app, a tray icon, a native window.
- Reaching the views from another computer or a phone. That needs its own spec: transport, pairing and a threat model of its own.
- Portal dashboard blocks themselves (the contract above is in this slice; the blocks are not).
- A Linux user service for the daemon.
- Fuzzing the parser (the hardening pass).

## Open

1. **Which slice starts the daemon from logon on Windows?** This spec assumes the slice before it. Recommendation, taken: if that has not merged when task 1 starts, task 0 does it with PR 393's `brain_platform::task`, and the task table below carries it.
2. **A new private endpoint, or a new message on the inference one?** Recommendation, taken: `brain_platform::ipc` takes an endpoint name, and the launcher uses its own (`control`), so restarting the model server never takes the launcher down and a launch never queues behind an embed.
3. **Hand written HTTP, or a small server crate?** Recommendation, taken: hand written, for the reasons under "What hosts it". If the parser grows past 400 lines, revisit before adding to it.
4. **The console flash on Windows.** `brain.exe` is a console program, so a Start menu entry that runs it flashes a console. Recommendation, taken: the entry starts it minimised for now; a small windowless launcher is a later task, not this slice.
5. **Should the daemon open setup by itself when it finds brain not set up?** Recommendation, taken: no. A tab that opens on its own is in the way (principle 2). The installer opens it once, and the agent's existing setup offer gains "or open setup in your browser", which calls `open_view`.
6. **PR 393's console question.** This flow replaces it. Recommendation, taken: PR 393 lands as it is; task 7 removes the console question and keeps `brain connect chatgpt` for power users, so the two PRs do not wait on each other.
7. **Browser test dependency.** Recommendation, taken: the hosted runners' own Chrome or Edge with `--dump-dom`, no Playwright or npm in the repository. If `--dump-dom` cannot follow the launch, the test drives Chrome's DevTools protocol from Python's standard library.

## Tasks

Each task is at most 800 lines of source (tests not counted), in this order, and each names the tests that fail on the code before it.

| # | Task | Source lines, about | Tests that fail on the old code |
|---|---|---|---|
| 0 | Only if the slice before has not done it: the daemon runs from logon on Windows with no console window, through `brain_platform::task`; `brain start` and `brain stop` work on Windows | 350 | `start_on_windows_registers_the_logon_task`, `the_logon_task_runs_the_daemon_with_no_window` |
| 1 | `brain_platform`: `ipc` takes an endpoint name; `web::Listener` binds `127.0.0.1` port 0 and drops other peers; `browser::open` with `ShellExecuteW`, `open`, `xdg-open`, stubbed by `BRAIN_BROWSER`; user only launch file write | 450 | `two_endpoints_of_one_data_folder_do_not_meet`, `the_web_host_listens_on_loopback_alone`, `the_browser_is_opened_with_no_secret_in_its_arguments`; repo rule `no_listener_binds_anything_but_loopback` |
| 2 | `brain::web` HTTP core: parser, caps, timeouts, connection limit, Host and Origin checks, security headers, the view table, embedded files | 700 | `a_request_for_another_host_is_refused`, `a_request_from_another_origin_is_refused`, `a_preflight_is_refused`, `every_answer_carries_the_security_headers`, `a_request_past_the_caps_is_refused`, `a_slow_client_is_dropped`, `connections_past_the_cap_are_refused`, `a_view_not_in_the_table_is_not_served`, `no_get_changes_anything`; repo rules `views_write_no_html_from_data`, `views_load_nothing_from_off_the_computer` |
| 3 | Sessions and launch: codes over the `control` endpoint, the launch file, `/session`, the bearer check, the daemon starting and stopping the host, `brain open`, "views: off" in `brain status` | 650 | `an_api_request_without_a_session_gets_nothing`, `the_view_files_are_the_same_with_and_without_a_session`, `a_launch_code_works_once`, `a_launch_code_expires_after_a_minute`, `a_launch_code_is_given_only_over_the_private_channel`, `the_launch_file_is_this_users_alone_and_goes_once_used`, `a_session_ends_when_the_daemon_stops`, `an_unused_session_ends`, `a_ninth_session_ends_the_oldest`, `the_daemon_runs_on_when_the_web_host_cannot_bind`, `brain_status_says_why_views_are_off`, `brain_open_starts_the_daemon_or_says_it_cannot`, `brain_open_says_when_the_browser_did_not_take_the_page` |
| 4 | Status view: `brain status` split into one gather function that the CLI and `/api/status` share; the view's files; the `open_view` agent tool; the real browser test in CI | 600 | `the_status_view_says_what_brain_status_says`, `the_open_view_tool_opens_a_view`, `a_note_title_with_markup_shows_as_text`, `the_status_view_renders_in_a_real_browser` |
| 5 | Setup and connect steps: folder choice, setup as a job with progress, each tool's connect, ChatGPT's form on PR 393's code | 750 | `setup_in_the_view_writes_what_brain_setup_writes`, `connect_in_the_view_runs_the_same_connect`, `a_key_typed_in_a_view_is_never_echoed_or_logged`, `a_skipped_step_resumes_where_it_was_left` |
| 6 | Import step: PR 392's screens as a view, the streamed upload with its cap, the import as a job, the upload removed after | 550 | `an_upload_is_removed_when_its_import_ends`, `a_long_import_does_not_hold_a_save` |
| 7 | Windows install: `install.ps1` starts the daemon and opens setup in place of PR 393's console question; the Start menu entry; `docs/install.md`, `SECURITY.md` "What brain listens on", `ARCHITECTURE.md` | 250 | `install_opens_setup_instead_of_asking_at_the_console` |
| 8 | macOS: `brain.pkg` postinstall opens setup; the browser test and launch tests run on the macOS runner | 120 | `postinstall_opens_setup` (`postinstall.test.sh`) |
| 9 | Linux: `xdg-open`, the "not running" path where no service exists, docs | 100 | `brain_open_on_linux_without_a_service_says_how_to_start` |

Every test above fails on `origin/main` at `4d43e414` because the module, route, command or script step it calls does not exist yet; each task's PR shows that failure on its parent commit.
