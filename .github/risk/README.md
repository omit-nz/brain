# The risk decider (report only)

Every pull request's `semver` job summary says which lane the change is in. Code decides it from the files changed;
no model is asked. **Nothing is enforced**: no status, no comment, and the lane step does not fail a PR over what it
reads. The decider's own tests are a gate like any other.

| Lane        | What it would mean                                                                                                                      |
| ----------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `needs-you` | The maintainer decides: a path on one of the lists in `rules.json`, a test on a list or with a guard word losing lines, or an unreadable diff. |
| `stronger`  | The stronger check: a strong path (plugins, connect and hook code, the daemon and MCP server, services, the build script, dependencies) or more than 800 lines.     |
| `alone`     | Would go by itself.                                                                                                                     |

`decide.mjs` is the rule and reads nothing of its own. `report.mjs` reads `rules.json` and the diff. `decide.mjs` is a copy of the one in
omit's monorepo; `report.mjs` began as one. A new risky area is a new pattern in `rules.json` with a path in `decide.test.mjs` that goes
red without it. Run the tests with `node --test .github/risk/*.test.mjs`.

## What still gets past

- A PR runs its own copy of the decider and its rules.
- A risky change in a file no list names, under the line limit.
- A test weakened without losing a line, such as an added `#[ignore]` or early return.
- A test written inside a source file.
- An exemption added to the repo rules in `crates/brain-repo-rules/tests/`: added lines in a test are not listed.
- The usage endpoint's address in `crates/brain/src/config.rs`.
- A file git calls binary counts no lines towards the limit.
