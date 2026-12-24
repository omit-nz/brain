# brain

Read `VISION.md` before you write a spec, a plan or a PR. It is the goal and the one test each principle sets for a feature.

- A spec in `docs/specs` or `docs/omit/specs` carries a `## Vision` section: the principles it serves, and any it bends, with why. `brain-repo-rules` fails a spec dated 2026-12-02 or later without one.
- A PR says which principles it serves and anything the person must now do themselves (the PR template asks).
- If your work drifts from `VISION.md`, stop and ask the maintainer. Do not decide it alone, and do not edit `VISION.md` to fit the work.
- How the code fits together: `ARCHITECTURE.md`, imported below. Each crate's own rules are in its `CONTEXT.md`, which loads when you work in that crate. Rules a test cannot hold: `CODING_STANDARDS.md`. Run the tests with `scripts/test.sh`.

@ARCHITECTURE.md
