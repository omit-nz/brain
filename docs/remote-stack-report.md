# Remote connector stack: report

The prototype on `proto/remote-connector` cut into six stacked branches for review. This branch is
cut from `main` and is never merged; it is updated after each branch is pushed.

## Status

Done. Nine branches are pushed: the six asked for, and `3b`, `5b` and `7b`, which hold tests that
would have taken 3, 5 and 7 over 800 lines. Each head passes the full workspace suite as a non-root
user with ONNX Runtime (see "Full suite on each branch").

On 21 December a second brief changed the work: review fixes on PR #406 (branch 2), and the spec
on `docs/remote-connector-spec` as the authority. On 22 December a third carried review fixes and
a later text of the spec into branches 3 to 7b; what it changed is under "Fixes of 22 December",
and where an older finding below says otherwise, that section is what the code does. Each branch
has the one below merged in; none was rebased or force-pushed. The spec file is on none of them.

## Branches

| Branch | Head | Added + removed | Full suite, passed |
| --- | --- | --- | --- |
| remote/2-mcp-state | 4b21def | 122 (98 + 24) | 3426 (21 December) |
| remote/3-serve | 07ff199 | 788 (775 + 13) | 3431 |
| remote/3b-serve-tests | 5a31709 | 113 (111 + 2) | 3434 |
| remote/4-tailscale | 24aa040 | 641 (613 + 28) | 3444 |
| remote/5-authorize | 32483b3 | 789 (779 + 10) | 3447 |
| remote/5b-authorize-tests | 361dbcf | 235 (235 + 0) | 3460 |
| remote/6-token | 55c9d41 | 518 (488 + 30) | 3466 |
| remote/7-mcp-route | 8b83e0e | 794 (727 + 67) | 3470 |
| remote/7b-mcp-tests | 67ae394 | 417 (416 + 1) | 3480 |

Line counts are `git diff --shortstat` against the branch below (main for 2). fmt and clippy
(workspace, all targets, warnings as errors) are clean on each. Order: 2, 3, 3b, 4, 5, 5b, 6, 7, 7b.

## Fixes of 22 December

Every new test was seen to fail: run on the code before the fix, or with the fault put back where
the old code could not compile it. Which of the two is named where it is not the first.

### 3 and 3b

- **hyper-util is an HTTP client too.** Only `brain` may list `hyper` or `hyper-util`, with
  default features off and no client feature: `client`, anything holding that word, or `full`. The
  feature is found on its own line, in the workspace's table, beside `workspace = true` and through
  one of brain's own features (`hyper/client`). `only_brain_lists_an_http_client`; each of those
  ways in was also taken out of the rule in turn, and the test failed each time.
- **No source reaches a hyper client.** `no_source_reaches_a_hyper_client` refuses `hyper::client`
  and `hyper_util::client`, in a group too, and a glob or another name for either crate. A line
  planted in a real source of brain failed it.
- 3b holds the stalled connection, body cap and failed accept tests, unchanged.

### 4

- **Funnel is a child.** `tailscale funnel <port>`, never `--bg`, in brain's process group, with no
  standard input. The marker file and its code are gone. Every new Unix test was run on the old
  code, and all failed.
- **Every stop ends it.** `brain_platform::stop::asked` listens for Ctrl-C, SIGTERM and SIGHUP, and
  on Windows for Ctrl-C, Ctrl-Break, console close, sign-out and shutdown, on tokio's `signal`
  feature in that crate. It listens before the child starts. `every_stop_ends_the_funnel_client`
  signals brain alone, then the group as Ctrl-C does, and for SIGHUP with its output closed.
- The child is ended before anything is printed, and a guard ends it if brain panics (that part is
  not tested). `funnel status --json`
  is then read for up to two seconds, and a port still served is said with the process to end.
- A child that ends by itself ends `brain remote on`, with an error.
- Without `--port`, `--tailscale` takes a port the system picks. The Mac app's binary comes before
  the PATH (a unit test, checked by swapping the order).
- Any Serve or Funnel config, a foreground session included, is left alone and named.

### 5 and 5b

- **No one could sign in from a browser.** The page's `Referrer-Policy: no-referrer` had a browser
  post the form with `Origin: null`, which was 403. It is `same-origin` now.
  `the_sign_in_form_is_taken_as_a_browser_posts_it` works out the Origin from the page's policy.
  It was also run in Chromium through a local TLS proxy, with both names pointed at this machine:
  the old head posted `Origin: null` and got 403; the new one posted its own origin, got 303 and
  landed on the callback with `code`, `state` and `iss`.
- `POST /authorize` takes brain's own Origin alone: an allowed app's and `null` are 403.
- `--allow-redirect` also refuses a query, a single quote and anything but printable ASCII, and two
  the brief did not name: a host that is only a port, and a `*` in the host, which would widen the
  page's policy.
- Deny sends `access_denied`, `state` and `iss`: the code did, and lines now hold it (checked by
  leaving `iss` out).
- `/register` refused only a text `token_endpoint_auth_method` other than `none`; one of another
  type passed. It is refused now.
- That markup in a `client_name` is shown as text is tested in 5b, where the page is, not in 7b
  (checked by taking the escaping out).

### 6

- **A 33rd app** takes the place of the oldest that never got a token, whose one-time code goes with
  it, and is refused only when all 32 have one (checked with the old refusal put back).
- **/token limits.** A refresh with a live token is counted by its sign-in alone, 20 a minute, and
  is served when the shared 20 are used up. A live token sent beside another grant type does not
  count as one. A token already used is not live, so past the shared limit a second use is 429, and
  ends its family only once it is read.

### 7 and 7b

- **Session and gaps.** A session `brain remote on` is run from is searched like any other. No gap
  is held without `--writes`, and the newest 256 with it.
- **Replies.** With the daemon stopped a remote app is told that and no more; after an update, that
  `brain remote on` needs restarting; with the config taken away while it serves, that brain is no
  longer set up, where it was offered the setup.
  `no_reply_names_a_tool_the_app_does_not_have` asks every tool served, with and without
  `--writes`, in five states: daemon stopped, another vault's index, a newer database, a record
  behind and no config. It also reads the instructions and the tool list. Each of the three
  wordings was put back and failed it.
- `due` and search read `no-ai` from the disk, tested with a tag added after the last index pass;
  `due` names no lost note. Both were red with their guard taken out.
- `server/discover` and `initialize` answer in `application/json`, `GET /mcp` is 405, and a token in
  the query string is 401. JSON and the query were red with the fault put in; 405 is rmcp's own
  answer and was only seen green.
- Every reply of `/mcp` says `Cache-Control: no-store`, which the spec asks of every reply and rmcp
  does not send.
- `docs/visibility.md` says a private note can be sent to an app signed in through `brain remote`.
- **A test that failed 3 times in 80 under load**, `a_token_has_120_requests_a_minute...`, sent
  300 KiB with a bad token and could be cut off before it read the 401. It now sends the headers
  alone: 160 runs under the same load, none failed.

## Findings and their fixes, 21 December

Every test named here was checked by putting the fault back (or removing the guard) and seeing
the test fail. Branch tests were run as root with ONNX Runtime; the full suite as a non-root user
is run on the top branch at the end.

### Branch 2, remote/2-mcp-state (PR #406 review)

- M1: `mcp::tests::a_server_gives_the_instructions_it_was_opened_with` opens a state with `"x"`
  and checks `get_info` says `"x"`. The stdio path is held by the existing it test
  `mcp::the_instructions_say_search_first_and_offer_capture`, which compares the `initialize`
  reply with the text; both turn red under their fault.
- M2: the doc comments on `Opened` and `open_state` say what they hold and do. M3: `state()` is
  `open_state()`.
- The comment on #406 was posted with `gh api`; the tool in this session appends a "Generated by
  Claude Code" footer to every comment, and editing the comment did not take it out. It is still
  there and needs removing by hand.

### Branch 3, remote/3-serve

- **A stalled body held its connection for ever.** Every request's body is now read in one place
  (`read` in `remote.rs`) under `tokio::time::timeout(read_time(), Limited::new(body, BODY))`:
  past ten seconds the reply is 408 with `Connection: close`, past 16 KiB it is 413. Test
  `remote::stalled_bodies_hold_their_connections_only_for_the_read_time` opens 32 connections
  that each send headers and part of a body, checks a 33rd is closed unanswered (the connection
  cap), then that each stalled one gets 408 and a new request is answered. Without the timeout it
  fails (checked by removing it); with the cap raised it fails too.
- **An accept error ended the server.** An error from `accept` is said once on stderr, until a
  connection is next taken, and the loop sleeps 100 ms before the next accept, so an error that
  stays does not spin. Test `remote::a_connection_that_cannot_be_taken_does_not_end_the_server`
  (Linux only) lowers the running server's file limit with `prlimit` to what it has open,
  connects, checks it is still running, raises the limit and gets an answer, and checks the error
  was said exactly once. Returning the error, as the prototype did, fails it; saying it on every
  try fails it too. That the pause stops a spin is not tested.
- **Host was checked only on `/mcp`.** The Host check is now in `route`, before every path, beside
  the Origin check. Test `remote::another_host_or_origin_is_refused_on_every_path` sends a
  rebound Host and a foreign Origin to the metadata, `/mcp` and an unknown path, and lets the
  public name and its own origin through. Removing either check fails it.
- **Body cap.** Test `remote::a_body_past_the_cap_is_refused`: 16 KiB plus one byte is 413, 16 KiB
  is read. Raising the cap fails it.
- **hyper in the source rule.** The change to `crates/brain-repo-rules/tests/source.rs` is its own
  commit (`0eb7f8d`), the prototype's, unchanged: a hyper with defaults off and no `client`
  feature is read as a server.
- From the spec: headers that stall, and a connection that sends nothing, are closed within the
  read time (added to the stalled test; it fails without `header_read_timeout`), and the metadata
  names the `--url` address when a request names `localhost` (in the Host test).
  `ARCHITECTURE.md` names the listener, and `docs/omit/specs/2026-12-10-other-ai-tools-design.md`
  notes at its head what the remote spec supersedes.
- The branch first came to 806 lines; a second commit (`652c6ab`) drops an integration test that
  repeated the unit test of the address rule, and a unit test of the Host port that the
  integration test covers.

### Branch 4, remote/4-tailscale

- Replaced on 22 December: Funnel no longer runs with `--bg`, and there is no marker file.
  `an_address_or_tailscale_is_named` stays.

### Branch 5, remote/5-authorize, and 5b

- **CSP form-action.** The page's `form-action` is `'self'` and every allowed callback, in full.
  Tested in `remote::a_sign_in_goes_back_only_to_an_allowed_app_and_only_with_the_code_on_screen`
  (claude.ai's) and, in 5b, `another_apps_redirect_is_allowed_only_once_named` (both). Fails with
  `'self'` alone.
- **The pairing code had no time limit.** It lasts 10 minutes (spec); one typed after that is
  refused and a new one printed. `remote::tests::a_pairing_code_works_once_and_not_past_ten_minutes_or_five_wrong_tries`.
- **A one-time code past its life.** An authorization code lasts a minute, but it is redeemed at
  `/token`, which is branch 6, so its expiry test is there.
- **Five wrong guesses rotate the code; the sign-in buckets are shared.** The first brief asked
  to fix both. The spec keeps both and says so ("Accepted for the first version: someone who knows
  the address can use up the 20 a minute sign-in limit, or replace the pairing code with five wrong
  tries, and so delay a sign-in. They cannot get in."), and asks for 20 a minute "for each sign-in
  step in all". The spec is followed: I had made the buckets per app and stopped the rotation,
  and took both back out.
- **20 a minute at handler level.** `remote::each_sign_in_step_takes_twenty_a_minute`: the 21st
  registration and the 21st authorize post are 429 with `Retry-After`.
- **--allow-redirect.** The spec's rule (https, a host, no user name, `#`, white space, `;` or
  comma): unit test `a_redirect_to_allow_is_an_https_address_with_nothing_that_ends_a_header`;
  registering, Origin and form-action for an allowed app in 5b.
- **Spec lines**: `/register` refuses an empty list and a redirect not allowed; a 33rd app is
  refused (changed on 22 December, in 6); `/authorize` refuses a missing or `plain` PKCE method, a `redirect_uri` that
  differs by a trailing slash, and a resource that is not brain's own, each on the page with no
  redirect; `state` comes back unchanged; `iss` is the `--url` address.
- **Over 800.** Branch 5 came to 923 lines. Tests of its smaller rules (canonical resource, origin
  of an address, how a typed code is read, the limit window, HTML escaping, a form name given
  twice, the wrong-code page, the `--allow-redirect` app) moved to `remote/5b-authorize-tests`,
  cut from 5; branch 6 is cut from 5b.

### Branch 6, remote/6-token

- `/token` takes form bodies. A code lasts a minute and is used once, right or wrong, and gives
  tokens only to the same `client_id` with the same `redirect_uri`, the same `resource` (kept with
  the code at `/authorize`) and the verifier of its S256 challenge:
  `remote::tests::a_code_is_used_once_by_its_own_sign_in_within_a_minute`, which also holds **the
  one-time code past its life** from the first brief's branch 5 item (it can only be tested where
  a code is redeemed).
- **Refresh reuse did not revoke the family.** Each sign-in starts a family; a refresh token is
  used once, only by its own `client_id`, and one shown again removes every refresh and access
  token of its family. `remote::tests::a_refresh_token_is_its_apps_once_and_a_second_use_ends_its_family`
  and, over HTTP, `remote::an_app_trades_its_code_for_tokens_and_refreshes_them`. Removing either
  revocation, or the client check, fails one of them.
- **Refresh bound to its client_id**: in the first test above (another app's `client_id` is
  refused and the token still works for its own).
- A resource other than brain's own is `invalid_target` (HTTP test). The newest 64 refresh tokens
  are kept, as digests (`tokens_are_kept_as_digests_and_the_newest_refresh_tokens_alone`).
- A refresh request may leave `resource` out; one that names a resource must name brain's own.
  Only brain's resource exists, so "only for its own resource" holds through `invalid_target`.

### Branch 7, remote/7-mcp-route, and 7b

Three commits: `5b200f9` the route and `mcp::Remote`, `44d27c9` the door's own no-ai filter,
`242a060` the docs.

- **Floors and `caller: None` (the main finding).** What I found: floors are folder tiers in
  `.brain-floor.toml`, behind a master gate, `brain_note::floor::floors_enabled()`, which is true
  only in a debug build with `BRAIN_FLOORS_ON=1`, so false in every release build. With the gate
  off, `callers::resolve` returns `Asker::Person` for every caller, `caller: None` included, and
  `Index::as_caller` returns at once: a release build hides nothing from anyone. With the gate on,
  `None` is `Asker::Unknown`, which meets only open floors. Neither path ever looked at the no-ai
  tag: on main `brain_note::kept_from_ai` has no caller at all (the 0.9.0 notes say search still
  gives a tagged note to the AI). So the prototype served no-ai notes, posts and the brief over
  `/mcp` in every build, and floors could not have stopped it.
- **The fix.** Per the second brief, the no-ai floor for every tool caller comes with #379, which
  makes any non-terminal caller `Asker::Model`, gate on or off, and hides tagged rows in
  `visible_notes`. I did not rebuild it. Until it lands, `44d27c9` is the door's own filter, in
  one commit to revert when #379 lands: a call carrying `mcp::Signed` reads each note it would
  show from its file (and its indexed text) and leaves out one tagged no-ai or unreadable, from
  the hits and the closest notes of a gap (room posts included), from `overtaken_by` and
  `older_than`, from `due` and the open notes, and as the target of `correct`; it drops the list of
  gone notes (whose tag cannot be read) and past-session exchanges that name the tag. Tests,
  each red on `5b200f9` (checked by putting that commit's `mcp.rs` back):
  `remote::a_no_ai_note_or_post_never_reaches_a_signed_in_app` (search with rooms, `due`,
  `correct`), `a_no_ai_note_is_not_among_the_closest_notes_of_a_gap` (with the test embedder),
  `past_sessions_hold_back_the_tag_and_the_company_search_private_notes` (needs ONNX Runtime; also
  holds that `search_company` never reads a private note). When the commit is reverted, keep its
  three tests: #379 must keep them green.
- **What a signed-in app may read** follows the spec, not the first brief: the first brief asked
  that a note that is not shared never reach `/mcp`; the spec says `search_my_brain` and `due`
  answer from all the person's notes, private ones included, with past sessions and room posts,
  and only `search_company` is shared-only. The spec is followed.
- **Should the connector be a registered caller?** Not now. A registered caller (`brain connect`)
  carries a tier the person states for the tool's account; with the gate off it changes nothing,
  and the tier of a claude.ai account cannot be known from the sign-in. With #379, `caller: None`
  from a process with no terminal resolves as a model, which is what `/mcp` is. If floors ship,
  the place to give an app a tier is the pairing page, keyed on `mcp::Signed`.
- **The caller type.** `mcp::Signed { client, origin }`: the `client_id` the access token was
  given to and the origin of the redirect it signed in through. It is made in `Auth::redeem`
  (`remote.rs`) and kept on every `Access` and `Grant` of the family; `App::mcp` gets it from
  `Auth::admits` and `mcp::Remote::handle` puts it in the HTTP request's extensions; rmcp carries
  the request's `Parts` into the call's context, where `Server::call_tool` reads it into
  `Server::signed`; `Server::blocking` passes it to `Call::signed`. It is read in `Server::blocking`
  (no brief for a signed call, and a line on the terminal naming the app and the tool) and, in the
  filter commit, in `Call::search`, `due` and `correct`.
- **No brief.** `brief_sent` starts set (`no_brief: true`), and a signed call never asks for one.
  `remote::a_signed_in_app_reads_with_the_reading_tools_alone` has a due note in the home, so a
  brief would carry it; it fails with both guards taken out.
- **The read-only test called capture with the wrong arguments.** It now calls `capture` with
  `{"text": ...}`, the argument capture takes (the `--writes` test saves with the same call), and
  expects the JSON-RPC error `tool not found`.
- **120 a minute, 256 KiB.** `remote::a_token_has_120_requests_a_minute_of_at_most_256_kib`: a
  body at 256 KiB is read, one byte more is 413, the 121st request in the minute is 429, and a
  300 KiB body with a bad token is 401 (the token is checked before the body is read). Changing
  either figure fails it.
- **docs/remote.md** is rewritten: no line about omit or about how the tests were built; it says
  what was not tried, as the spec asks, and what leaves the computer as the spec has it.
- **Over 800**: the 2026-07-28 protocol test is in `remote/7b-mcp-tests`.

### Dependencies

No crate is new to the tree; three enter `Cargo.lock` as dependencies of features turned on:
`httpdate` (hyper's server writes the `Date` header), `sse-stream` and `tokio-stream` (rmcp's HTTP
server). What brain names, and why:

| Crate or feature | For |
| --- | --- |
| `hyper`, defaults off, `server` and `http1` | the HTTP/1.1 listener; no `client`, no HTTP/2 |
| `hyper-util`, defaults off, `tokio` | `TokioIo` (a tokio stream as hyper's IO) and `TokioTimer` (the header time limit) |
| `http-body-util` | `Limited` (body caps), `Full` and `BoxBody` (replies), `collect` |
| `form_urlencoded` | the sign-in's query strings and form bodies, and the redirect's query |
| `base64` (already a workspace dependency) | tokens, codes and the PKCE challenge, base64url |
| tokio `net`, `sync`, `time` in brain; `signal` in brain-platform | the listener, the connection semaphore, the read time limits; the stop signals |
| rmcp `transport-streamable-http-server` | `/mcp` as rmcp's stateless Streamable HTTP service |

Nothing here is platform-specific; the code builds the same on macOS, Windows and Linux. Only
Linux was built and run here; CI runs the other two. The accept-error test runs on Linux only
(`prlimit`), and the Tailscale tests on Unix only (a shell stand-in).

## Full suite on each branch

`cargo nextest run --workspace --locked` from a test archive, as `ubuntu` with ONNX Runtime 1.24.2,
on 22 December on each head in the table but 2, which is unchanged: no failures,
12 skipped on each. The archive was built with optimisation level 1 and no debug info, for speed;
debug assertions and overflow checks stay on. A first run of 7 and 7b failed five `brain-platform`
file id tests, because the build's temporary folder belonged to root and the test user could not
write there; with that put right both were run again in full, and those are the runs in the table.
`clippy --features team-sync` is clean on 7b; the team-sync tests were not run.

## Test failures on main and on the prototype

Run on 21 December with `cargo nextest run --workspace` from a test archive, as the non-root user
`ubuntu`, with ONNX Runtime 1.24.2 from `scripts/fetch-ort.sh` (`ORT_DYLIB_PATH` set), the model
cache in that user's home, and four test threads.

| Tree | Tests run | Failed |
| --- | --- | --- |
| `origin/main` at `af08b99` | 3425 (12 skipped) | none |
| `origin/proto/remote-connector` at `e4974a9` | 3443 (12 skipped) | none |

So none of the 41 failures the prototype's author saw is a failure of either tree: with ONNX
Runtime present and not as root, every mcp test passes on both. A first run as `ubuntu` failed 58
tests (31 of them mcp, gaps and sessions tests, the rest usage, update and TLS) because the
proxy's CA bundle, which the environment names in `SSL_CERT_FILE` and `CURL_CA_BUNDLE`, sat under
`/root` where that user could not read it, so the embedding model could not be fetched and no
HTTPS client loaded a certificate. With the bundle readable, all passed.

## Not shown, and what to know

- Nothing was tried against claude.ai, a real Tailscale Funnel, Cloudflare, macOS or Windows.
  `brain-platform` type-checks for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`; no stop
  signal was run on either, and `brain` itself was built only for Linux.
- That the Mac app's own binary acts as the command line when brain starts it is not checked.
- brain says it is reachable once the Funnel client has started, not once Funnel answers. Where
  Funnel is not yet allowed on the tailnet, the client's own words on the screen say so.
- The closed terminal is stood in for by a SIGHUP with brain's output closed, not a real terminal.
- An app that sends a large body with a dead token can see its connection closed before it reads
  the 401. brain does not read a body it has not let in.
- With another vault's index, the reply names the notes folder by its full path, to a remote app as
  to any other. The spec does not speak of it and it was left.
- That the 100 ms pause after an accept error stops a spin is not tested; the test holds that the
  error is said once and the server answers after.
- Reverting `44d27c9`, the door's own no-ai filter, when #379 lands now conflicts in
  `tests/it/remote.rs` alone. Keep the tests there.
- Wrong guesses still replace the pairing code after five tries, and the register and authorize
  limits are in all, not per app: the spec accepts both as a delay that lets no one in.
