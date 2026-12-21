# Remote connector stack: report

The prototype on `proto/remote-connector` cut into six stacked branches for review. This branch is
cut from `main` and is never merged; it is updated after each branch is pushed.

## Status

In progress. Branches 2 and 3 are pushed; branch 4 is next. The baseline runs of `main` and the
prototype are running again after a first run that could not read the proxy's CA bundle as the
non-root user (an environment fault, not the code's; see below).

## Branches

| Branch | Head | Added + removed | Build, clippy, tests |
| --- | --- | --- | --- |
| remote/2-mcp-state | ed96b4a | 88 (64 + 24) | fmt, clippy (workspace, all targets) clean; the brain crate's MCP tests and its unit tests pass (406) |
| remote/3-serve | 652c6ab | 777 (773 + 4) | fmt, clippy clean; remote tests (8) and brain-repo-rules pass |
| remote/4-tailscale | not yet | | |
| remote/5-authorize | not yet | | |
| remote/6-token | not yet | | |
| remote/7-mcp-route | not yet | | |

## Findings and their fixes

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
- The branch first came to 806 lines; a second commit (`652c6ab`) drops an integration test that
  repeated the unit test of the address rule, and a unit test of the Host port that the
  integration test covers.

## Test failures on main and on the prototype

Run with ONNX Runtime present (`ORT_DYLIB_PATH` set) and as a non-root user. Filled in when the
runs finish.

## Not done

Nothing yet.
