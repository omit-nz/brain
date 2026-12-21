# Remote connector: reaching your own brain from a web chat app

Status: design, not yet on main. 21 December 2026. Written against `origin/main` at `af08b99` (workspace 0.9.0). A prototype branch exists and lands as the pull requests under "Landing order". Not yet tried against claude.ai itself: see "Not verified".

**Ruled by the maintainer, 21 December 2026.** (a) `brain remote on` as a command is fine for the first version; a window behind one yes/no question stays the follow-up, and the feature does not count as done until it exists (principle 3). (b) The `source.rs` rule that only brain lists an HTTP client is relaxed for a server-only `hyper`, with the smallest footprint that works on macOS, Windows and Linux: the fewest new crates and features, and nothing beyond the listener.

A person who uses Claude in a browser, or on their phone, cannot reach brain today: brain's MCP server speaks only over stdio to an app on the same computer. claude.ai takes remote MCP servers as custom connectors, so brain can serve one. The notes stay where they are; only what a search returns, at the moment it is asked for, goes to the app that asked.

## What the design holds to

| Held to | Why |
|---|---|
| brain listens on `127.0.0.1` only; a tunnel the person owns carries it out | Nothing on their network or the internet reaches brain except through a door they opened |
| No long-lived secret is ever part of an address | A URL is copied, logged and shared; a header and a form body are not |
| A token only after the person types a pairing code shown on their own screen | Knowing the address opens nothing |
| Reading by default; saving only with `--writes` | A web app that can be talked into a write can only read unless the person chose otherwise |
| Tokens live in the serving process only, as digests | Turning it off signs every app out, and nothing about them is on disk |
| No hosted service, no new telemetry | A third party would read notes; principle 5 |
| One command on, one command off | `brain remote on --tailscale`, then Ctrl-C or `brain remote off` |

## What a web chat app needs (read 21 December 2026)

From Anthropic's connector pages and the MCP specification. Every line names its page; all were read on 21 December 2026, except where a stored copy's date is given.

- **Transport.** Streamable HTTP; legacy HTTP+SSE still works but is being deprecated ([build guide](https://claude.com/docs/connectors/building/index.md)). Claude asks `server/discover` first and falls back to `initialize`, and some connections use `initialize` without asking, so one endpoint must answer both protocol eras ([elicitation](https://claude.com/docs/connectors/building/elicitation.md)). The current specification, 2026-07-28, has no sessions and no GET stream; a server answers POST with plain JSON and GET with 405 ([transport, stored copy of late October 2026](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http.md)). Cloudflare's quick tunnels do not carry SSE ([trycloudflare](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/do-more-with-tunnels/trycloudflare/)), another reason to answer in JSON.
- **Sign-in.** OAuth with dynamic client registration (DCR) or client ID metadata documents (CIMD), or no auth, or a static header ([authentication](https://claude.com/docs/connectors/building/authentication.md)). Claude uses CIMD only when the authorization server says it supports it, and DCR otherwise. PKCE S256 always. A request without a token gets 401 with `WWW-Authenticate: Bearer resource_metadata=...` (RFC 9728); the `resource` there must equal the URL the person typed, path included, and only the first authorization server is used. Claude sends the RFC 8707 `resource` in canonical form on both requests. The token endpoint takes form bodies and answers `invalid_grant` for a dead refresh token; Claude refreshes on a 401 and before expiry. Discovery, registration and token calls time out at 10 seconds, refresh at 30. The callback for web, Desktop, mobile and Cowork is `https://claude.ai/api/mcp/auth_callback`.
- **The specification on sign-in** ([authorization, stored copy of late October 2026](https://modelcontextprotocol.io/specification/latest/basic/authorization)): protected resource metadata is required, at the `WWW-Authenticate` pointer, then `/.well-known/oauth-protected-resource/<path>`, then the root. DCR is now deprecated in favour of CIMD but kept for compatibility ([client registration](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration.md)). A server checks a token's audience and passes no token on. 2026-07-28 adds the RFC 9207 `iss` parameter on the authorization response.
- **Reach.** Port 443 only ([help article](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp.md)); public DNS with an IPv4 A record, no private or CGNAT address; a redirect to another host drops the Authorization header; a strict Origin or Host check can turn Claude away ([troubleshooting](https://claude.com/docs/connectors/building/troubleshooting.md), [testing](https://claude.com/docs/connectors/building/testing.md)). About 150,000 characters per tool result and 240 seconds per call ([build guide](https://claude.com/docs/connectors/building/index.md)).
- **Who connects.** For claude.ai, Desktop, Cowork and the mobile apps, the connection comes from Anthropic's cloud, not the person's device ([help article](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp.md)); egress ranges are on [IP addresses](https://platform.claude.com/docs/en/api/ip-addresses), which Anthropic says not to use as the only control.

## How a local server is reached

| Way | Who sees the traffic | Fit |
|---|---|---|
| Tailscale Funnel | Funnel's relays carry TLS they cannot decrypt; the Tailscale client on the person's computer terminates it ([Funnel](https://tailscale.com/kb/1223/funnel), page validated January 2026) | Port 443 is one of its three ports; `tailscale funnel <port>` in the foreground lasts as long as that process, and `tailscale funnel --https=443 off` does not reach it ([source, v1.90.0](https://github.com/tailscale/tailscale/blob/v1.90.0/cmd/tailscale/cli/serve_v2.go)); with `--bg` it resumes after a reboot, without it it does not ([CLI](https://tailscale.com/kb/1311/tailscale-funnel)). Needs MagicDNS and HTTPS on the tailnet. Whether a Funnel name has an IPv4 A record is not documented: check with `dig +short A` before relying on it |
| Cloudflare Tunnel | Cloudflare's edge sees requests and replies in plain text (it applies its WAF to them, [Tunnel](https://developers.cloudflare.com/tunnel/index.md); an inference, not a stated fact) | Works; a quick tunnel's name changes each run, so the connector must be added again. Cloudflare's "Block AI Bots" rule blocks Claude ([issue 80](https://github.com/anthropics/claude-ai-mcp/issues/80)) |
| ngrok | ngrok's cloud terminates TLS unless agent TLS termination is set up ([TLS termination](https://ngrok.com/docs/gateway/tls-termination.md)) | Works; the free plan has one fixed domain and 20,000 requests a month |
| A hosted relay (omit's or anyone's) | The operator, unless it only passes TLS through | Ruled out: a new hosted service, and a third party reading notes |
| Anthropic's MCP tunnels | A proxy inside the person's network | Enterprise plans only ([overview](https://platform.claude.com/docs/en/agents-and-tools/mcp-tunnels/claude-enterprise/overview.md)) |

## Options

### A. brain signs apps in itself, behind the person's own tunnel (recommended)

`brain remote on` serves Streamable HTTP and a small OAuth 2.1 authorization server on `127.0.0.1`. The person's tunnel, Tailscale Funnel by default, gives it a public HTTPS name. claude.ai registers itself (DCR), opens the sign-in page, and the person types the pairing code `brain remote on` printed on their own screen. brain sends a one-time code back to claude.ai's callback, and claude.ai trades it, with its PKCE verifier, for an access token (an hour) and a refresh token (used once).

- Works with every app that speaks the connector spec, not only Claude.
- No long-lived secret is ever in a URL, and no token is stored outside the serving process.
- Funnel keeps TLS on the person's computer, so no relay reads a note.
- Costs the most code of the three: about 3,000 lines with its tests and docs (the table under "Landing order").

### B. A static key in a header

brain prints a long random key; the person pastes it as the connector's API key, which claude.ai now offers on every plan ([add a connector](https://claude.com/docs/connectors/custom/add-unlisted.md)).

- Smallest: no sign-in pages, no token store.
- But the key lives forever, in the person's clipboard and in each app's settings; it is never rotated; revoking it means a new key typed into every app; and ChatGPT's listed connectors take no fixed keys. Worth adding later as a power-user door beside A, not instead of it.

### C. A relay brain dials out to

brain opens a WebSocket to a relay that serves the public address, so the person installs no tunnel.

- Easiest for the person.
- But someone has to run the relay, which this design rules out, and the relay reads every request unless it only forwards TLS to a certificate brain holds, which is a large build of its own.

**Recommendation: A, with Tailscale Funnel as the tunnel brain turns on and off itself, and `--url` for any other tunnel the person runs.**

This reverses part of `docs/omit/specs/2026-12-10-other-ai-tools-design.md`, which says brain opens no port and gains no listener or OAuth. That spec reaches ChatGPT through its vendor's own tunnel, and that way stays as it is. Claude on the web and on a phone offers no such tunnel, so for apps like it brain listens on `127.0.0.1`, and only while `brain remote on` runs.

## What will be built

- `brain remote on --tailscale` (or `--url https://<host>` for another tunnel) serves until Ctrl-C or `brain remote off`. `--port` picks the local port (8787). `--writes` adds saving. `--allow-redirect <url>` lets another app's sign-in callback register beside claude.ai's; it must be an `https` address with a host and no user name, fragment, white space, `;`, comma or line break, because it goes into the page's `Content-Security-Policy` and the `Origin` check.
- `brain remote off` stops it, which signs every app out, and turns off a Funnel brain left on. `brain remote status` says whether it runs.
- Funnel runs in the foreground as a child of `brain remote on`, never with `--bg`: a clean stop ends the child and a reboot does not bring it back. A killed or crashed `brain remote on` can leave the child running with the port free for another program, so brain starts it in a process group of its own and marks its process id and start time as soon as it starts it. A `tailscale` on the PATH can be a shell script whose child is the real client, so on macOS brain takes the app's own binary first, and it ends the whole group, never the one process. Finding the mark with no serving process, the daemon, `brain remote on` and `brain remote off` each end that exact group. The mark is cleared only once `funnel status --json` shows no foreground session to brain's port; while one is there the mark stays and brain says the Funnel is still up and to end the `tailscale` process. None of them runs `tailscale funnel ... off`, which cannot reach a foreground Funnel and could remove the person's own config. A Serve or Funnel config that was already there, foreground sessions included, is left alone, and `--tailscale` says so and stops.
- Code: `crates/brain/src/remote.rs` (the HTTP server, the sign-in, the tunnel), and `mcp::Remote` in `crates/brain/src/mcp.rs`, which serves the existing tools through rmcp's Streamable HTTP service, stateless and in JSON, with every tool but the chosen ones removed from its router.

### Dependencies

No crate brain names is new to the tree. `hyper` (server side, HTTP/1.1), `hyper-util`, `http-body-util` and `form_urlencoded` were already built for `reqwest`; brain will name them, with only the server features the listener needs, the same on macOS, Windows and Linux. `base64` was already a workspace dependency. rmcp's `transport-streamable-http-server` feature and tokio's `net`, `signal`, `sync` and `time` features will be turned on. The Funnel child's group is ended with `rustix` on macOS and Linux and `windows-sys` on Windows, both already named by `brain-platform`. `rustix` reads no start time: that comes from `/proc` on Linux, `/bin/ps` on macOS and `windows-sys` on Windows, so no crate is added. Three crates enter `Cargo.lock` as their dependencies: `httpdate` (hyper's server), and `sse-stream` and `tokio-stream` (rmcp's HTTP server).

The repo rule `only_brain_lists_an_http_client` (`crates/brain-repo-rules/tests/source.rs`) counts `hyper` as a client. The third pull request changes it: `hyper-util` joins the list beside `hyper`, and `brain` may list either with default features off and no client feature (`client`, `client-legacy` and the like); a planted one still fails. The same pull request adds the listener to `ARCHITECTURE.md` and notes at the head of `docs/omit/specs/2026-12-10-other-ai-tools-design.md` that this document supersedes its "no port, no listener, no OAuth" lines for apps with no tunnel of their own.

### Sign-in

- `/.well-known/oauth-protected-resource` and `/.well-known/oauth-protected-resource/mcp`: `resource` is `https://<host>/mcp`, the one authorization server is `https://<host>`.
- `/.well-known/oauth-authorization-server` (and the OpenID path, with the same body): S256 only, `none` as the only client authentication, `authorization_response_iss_parameter_supported`. CIMD is not advertised, so Claude registers with DCR.
- `/register`: JSON; refused unless every redirect address is one the person allowed (claude.ai's, and any named with `--allow-redirect`). The list of redirect addresses must not be empty, and each app keeps its own. At most 32 apps are held: a new one takes the place of the oldest that never got a token, and is refused only when all 32 have one.
- `/authorize`: a page naming the app and where it signs in for, and what it may do; it asks for the pairing code. It keeps the `resource` with the one-time code and refuses one that is not brain's own. `state` goes back unchanged, with `access_denied` too. The page cannot be framed and posts only to itself. Allow with the right code redirects with `code`, `state` and `iss`; Deny redirects with `access_denied`, `state` and `iss`. An error in the app's own request is shown on the page and never sent to an address.
- The pairing code is 8 characters from 30 letters and digits that are not mistaken for one another (about 6.6 x 10^11 codes). It is used once; ten minutes or five wrong tries replace it. Each new one is printed only on the person's screen.
- `/token`: authorization code with PKCE S256 (the code lasts a minute and is used once, right or wrong), and refresh tokens that rotate; a resource other than brain's own is `invalid_target`.
- `/mcp`: a bearer token from this run, or 401 with the `resource_metadata` pointer. The token is taken off the request before it reaches the MCP service.

### Tools exposed

| Tool | By default | With `--writes` |
|---|---|---|
| `search_my_brain`, `search_company`, `due` | yes | yes |
| `capture`, `correct` | no | yes |
| every other tool (rooms, share and share off, hours, clients, setup, tutorial, confirm, reports, turning updating on) | no | no |

A remote server never hands a call on to a newer installed brain, as the stdio server does after an update, because that server would list every tool. The AI is given instructions that name only the tools it has, and its replies keep to the same rule: where another door would be told to call `turn_updating_on`, a remote app is told only that brain's background updating is not running.

`/mcp` sends no session brief. The brief holds due notes and memory indexes that no shared or `no-ai` check filters, and a stateless server has no first call of a session to put it on, so `brief_sent` starts set and no reply carries it.

### Limits

- 120 MCP requests a minute per token; 20 a minute for each sign-in step (register, authorize, token) in all, not counting a `/token` request that carries a live refresh token, so junk requests cannot use up a signed-in app's refresh budget; 429 with `Retry-After` past either.
- 256 KiB per MCP request body, 16 KiB per sign-in body; 32 connections at once; 10 seconds to send headers.
- A browser's `Origin`, when sent, must be brain's own address or an allowed app's; `Host` must be the public name or loopback.

### What leaves the machine and what does not

- Leaves, to the app that asked and its vendor: the question the AI searched for, and what brain answers it with: notes that match (title, path, dates, text, within the 32,000 byte reply cap), the "closest notes" of a gap, matching lines of past sessions and, if asked, room posts. No session brief. With `--writes`, what the app saves goes the other way, into the inbox.
- Leaves, through the tunnel: the same bytes. With Funnel they are encrypted end to end to this computer. With Cloudflare or ngrok, that company can read them.
- Stays: the notes folder, the index, the record, every other note, the pairing code (shown only on screen), the tokens (in memory, as digests).
- Counted: a remote call is counted as door `other` in brain's own daily usage counts, which hold no note text or question. `brain usage off` stops their sending, and they are still counted on this machine. As for any AI tool, a question no note answers is kept word for word on this machine, in `activity.db`, as a gap. Nothing new is sent, and no new report field was added.

### What a signed-in app may read

- A remote app is a model. A note or room post tagged `no-ai` is as though it were not there, in every reply, whatever the build's features.
- That floor is not on `main` yet: `brain_note::kept_from_ai` has no caller there. It arrives with #379 and the pull requests under it, which make every tool caller a model. `/mcp` resolves as such a caller and does not land before #379. No earlier pull request here serves a note.
- `search_company` answers from shared notes only. `search_my_brain` and `due` answer from all the person's other notes, private ones included, with past sessions and room posts, as for any AI tool of theirs: signing an app in is the yes principle 5 asks for. `docs/visibility.md` says a private note never leaves the person's machine; pull request 7 amends it to name this door, there and where it says past session text is never sent.
- `due` names no lost note through `/mcp`: a deleted note has no text left to read for the tag.
- Every app holding a token is treated alike.

### What must hold

Each line has a test in the pull request that brings it.

- A `no-ai` note and a `no-ai` post never appear through `/mcp`: search, with rooms and past sessions, `due`, the closest notes of a gap, and the replies to a save. Without `--writes`, `capture` and `correct` are not there to reply. A private note never appears through `search_company`.
- A request's headers arrive within 10 seconds, which also closes an idle connection, and its body within 10 seconds more. Headers that stall and a body that stalls are each cut off.
- A failed `accept` is logged and serving goes on.
- No reply from `/mcp` carries the session brief.
- `due` through `/mcp` lists no lost note.
- No reply from `/mcp` names a tool the app does not have, with the daemon stopped included.
- Deny redirects with `access_denied`, `state` and `iss`.
- `/register` refuses an empty list of redirect addresses, and `--allow-redirect` refuses an address outside the rule under "What will be built".
- `/authorize` needs a `redirect_uri` equal, as an exact string, to one the same app registered, and PKCE with S256: a missing or `plain` method is refused. It keeps the `resource` with the code and refuses one that is not brain's own, and returns `state` unchanged.
- `/token` gives tokens for a code only to the same `client_id`, with the same `redirect_uri` and `resource` and the matching verifier. A refresh token works only for its own `client_id` and `resource`.
- The addresses in both metadata documents and `iss` come from `--url` or the tunnel's name, never from the `Host` header.
- `Host` is checked on every route. `Origin` is checked when sent.
- Each limit under "Limits" refuses one past its figure: 120 and 20 a minute, 256 KiB and 16 KiB bodies, a 33rd connection, a 33rd app when all 32 have a token.
- A 33rd app replaces the oldest without a token. A live refresh token is served when the `/token` limit is used up.
- After the serving process is killed, a running daemon ends the Funnel child it left, and so does the next `brain remote on` or `off`. A mark whose process is gone ends nothing: the person's own Serve or Funnel config is left as it was. The mark is kept while status still shows a session to brain's port. The fake `tailscale` refuses `off` for a foreground session.
- With a `tailscale` that is a wrapper script without `exec`, a clean stop and the cleanup after a kill each end the client too.
- `--tailscale` refuses when a Serve or Funnel config exists, a foreground session included.
- The sign-in page's `Content-Security-Policy` names each allowed callback in `form-action`.
- A one-time code lasts 1 minute and is used once. The pairing code lasts 10 minutes, then a new one is printed.
- An access token lasts an hour. A refresh token is used once and lasts no longer than the serving process, the newest 64 being kept; using one again revokes its family.

Accepted for the first version, from someone who knows the address. For as long as they keep at it, they can delay a new sign-in, by using up a 20 a minute limit, replacing the pairing code with five wrong tries, or registering apps until a waiting one is pushed out. They can stop every request, signed-in apps included, for as long as they hold all 32 connections open. They cannot get in.

Also accepted: the daemon is a managed service on macOS only. Where none is running (Linux or Windows without `brain daemon`, or a stopped one), a Funnel left by a killed `brain remote on` stays up until the person runs `brain remote on` or `off`. A kill in the instant between starting the child and marking it leaves a Funnel no command ends: it stays up until the person ends the `tailscale` process or restarts the computer, and `--tailscale` refuses until then.

## Landing order

Each pull request is green on its own and under 800 changed lines; tests that would push one over go in a further pull request on top.

| | Pull request | About |
|---|---|---|
| 1 | This document | 190 |
| 2 | A refactor in `mcp.rs` that the remote server needs, behaviour unchanged | 110 |
| 3 | `brain remote on\|off\|status` with `--url`, the server loop, the metadata routes; `/mcp` answers 404 | 650 |
| 4 | `--tailscale`: the Funnel child, its mark and the daemon's cleanup | 450 |
| 5 | `/register`, `/authorize`, the pairing code, the rate limits | 750 |
| 6 | `/token`: PKCE, access and refresh tokens | 450 |
| 7 | `/mcp` with the tools, `--writes`, the person-facing page; after #379 | 750 |

4 and 5 follow 3 in either order.

## Not goals

- A hosted relay, a directory listing, or anything run by omit.
- Keeping apps signed in across a restart of `brain remote on`: they sign in again with a new code. Persisting grants is later, and needs the config-change rule in `CODING_STANDARDS.md` worked through.
- CIMD: it means fetching an address an unauthenticated caller names, from the person's computer. Later, limited to known hosts.
- Writing the setup into Claude for the person: they add the connector themselves.

## Vision

Numbers are `VISION.md`'s.

- **1, joins what the person already uses:** the person's own chat app and their own tunnel; no new account with omit.
- **2, never in the way:** the stdio server is unchanged; the remote one runs only while the person runs it.
- **3, no commands (bent for the first version):** the normal path is a command, `brain remote on`. Opening one's notes to the internet should be a deliberate act at the person's own computer, and the pairing code has to be seen there anyway. A window the daemon opens behind one yes, which shows the code, is the follow-up, and the feature is not done until it exists.
- **5, local first:** the notes stay put; what leaves goes only to the app the person signed in, and with Funnel no one in between can read it. Cloudflare and ngrok are named as reading the traffic. Content tagged `no-ai` reaches no model: see "What a signed-in app may read".
- **6, consent first:** nothing is reachable until the person runs the command and types the code; saving needs a second, separate choice.
- **8, say only what a release does:** the docs page will say "from the next release" and name what was not tried against claude.ai.
- **9, model agnostic:** the sign-in follows the MCP specification, not one vendor's API, so any app that takes remote connectors can use it with `--allow-redirect`.

## Not verified

- Not tried against claude.ai itself, a real Tailscale Funnel, or Cloudflare. The tests drive the HTTP surface the way the documents describe Claude's client, and stand a fake `tailscale` in for the real one.
- Whether Funnel names publish the IPv4 A record Claude needs.
- What `Origin`, if any, Claude's servers send: brain accepts none, or claude.ai's.
- That ending the Tailscale client drops its Funnel: read in Tailscale's source (v1.90.0, the session is deleted when its client disconnects), not run. Which installs put a wrapper on the PATH.
