# One sentence per line: report

Base: main at `3fa88b4`. Branch: `cloud/one-sentence`. Only Markdown files change.

## What changed

- One sentence per line in `processes/*.md`, in the long paragraphs of `crates/*/CONTEXT.md` and in the prose paragraphs of `ARCHITECTURE.md`. Router lines, and `CONTEXT.md` lines of 200 bytes or less, stay as they were.
- The sharing and vault identity paragraphs moved word for word from `ARCHITECTURE.md` to `processes/sharing.md` and `processes/vault-identity.md`. `brain`, `brain-index` and `brain-note` import both, and the router names both. `ARCHITECTURE.md` goes from 8,607 to 6,867 bytes.
- `docs/omit/specs/2026-12-07-live-rooms-design.md` pointed to the sharing paragraph in ARCHITECTURE. It now points to `processes/sharing.md`. This is the one place where a word was replaced.

## The two pages against the code

The pages on `docs/one-sentence-per-line` hold the same words as the paragraphs on main. Each claim was read against `share.rs`, `daemon.rs`, `setup.rs`, `config.rs`, `import/`, `brain-index`'s `vaults.rs`, `sharing.rs` and `store.rs`, and `brain-platform`'s `fs.rs` and `dialog.rs`. None was found wrong, so no wording changed. The macOS behaviour was read, not run.

One list is shorter than the code: the sharing page gives three examples of a notice, and `store::NOTICES` has seven kinds. The other four are about restored hours, files of an earlier release and lost fences.

## Checks

- Word check of pull request 450, with the base set to `3fa88b4`: `28 files, 10006 words, 0 differences`. It does not cover the live rooms spec, whose one replaced word is above.
- The 20 changed `ARCHITECTURE.md`, `processes` and `CONTEXT.md` files, rendered before and after with a CommonMark parser, the two moves accounted for: 0 differ.
- `cargo test -p brain-repo-rules`: 159 passed, 1 ignored. `cargo nextest` is not installed here, so `cargo test` was used in place of `scripts/test.sh`.
- `cargo test` of `brain-note`, `brain-names`, `brain-platform`, `brain-seal`, `brain-wire`, `brain-relay`, `brain-report` and `brain-release`: 3 tests failed, and the same 3 fail on main at `3fa88b4`:
  - `brain-note` `an_unreadable_folder_is_skipped_and_the_walk_goes_on`: the tests ran as root, which can read the folder. It passes as another user.
  - `brain-platform` `outside_macos_a_window_is_unsupported` and `with_no_stand_in_there_is_something_to_ask_only_where_windows_open`: each passes when run alone. `cargo test` runs them in one process with tests that set a stand-in window.

## Not run

- macOS and Windows: nothing.
- `brain-index`: its build fetches the reranker model, and that host is refused here. `brain-index` and every crate built on it (`brain`, `brain-hours`, `brain-money`, `brain-work`, `brain-serve`, `brain-reflex`, `brain-sync`) were neither built nor tested. `brain-usage` was not run either.
- CI: no run exists for this branch. `ci.yml` has no `workflow_dispatch`, so it cannot be dispatched; it runs on a pull request, the merge queue or a push to main.

## Left as it was

- The first six sentences of the Platforms paragraph in `ARCHITECTURE.md` stay on one line. `KEPT` in `crates/brain-repo-rules/tests/context.rs` matches them as one text, and breaking them needs a change to that test.
- That test's `SPANNING` list does not name the two new pages, so a change that drops a crate from both the router line and its imports would pass. A mismatch between the two still fails. `ROUTER_MAX` stays at 9,000. Pull request 450 changed all three.
- No test holds the one sentence per line layout.
