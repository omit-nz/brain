# Remote connector stack: report

The prototype on `proto/remote-connector` cut into six stacked branches for review. This branch is
cut from `main` and is never merged; it is updated after each branch is pushed.

## Status

In progress: setting up the toolchain (cargo-nextest, ONNX Runtime) and the baseline test runs.

## Branches

| Branch | Head | Added + removed | Build, clippy, tests |
| --- | --- | --- | --- |
| remote/2-mcp-state | not yet | | |
| remote/3-serve | not yet | | |
| remote/4-tailscale | not yet | | |
| remote/5-authorize | not yet | | |
| remote/6-token | not yet | | |
| remote/7-mcp-route | not yet | | |

## Findings and their fixes

Filled in as each branch lands.

## Test failures on main and on the prototype

Run with ONNX Runtime present (`ORT_DYLIB_PATH` set) and as a non-root user. Filled in when the
runs finish.

## Not done

Nothing yet.
