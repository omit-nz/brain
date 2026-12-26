# Which pull requests could merge without the owner's label

Branch `ci/risk-paths`, measured on 26 December 2026 against main at `3b1feb1e`. **1 of the last 50 merged pull requests would have needed no label: #400.** Nothing is wired in: no workflow, ruleset or queue reads this, and pull requests merge as before.

## The check

`scripts/safe-paths.txt` lists what is safe. Everything else is risky, so a new folder is risky until someone lists it. `scripts/risk-paths.sh <base> <head>`, or the same script with paths on stdin, prints `no label needed`, or `label needed` with the paths that need it. A rename or delete counts the old path and the new. No paths, a list it cannot read or a git error means label needed. `scripts/risk-paths.test.sh` holds this with planted faults.

## What is safe

| Listed | Why |
|---|---|
| `docs/omit/plans/20*.md`, `docs/omit/specs/20*.md`, `docs/specs/20*.md` | Designs and build plans. Nothing ships or runs them; repo tests read them only for dashes, emojis and a Vision section. What is built from one is a pull request of its own, checked by its own paths. |

Only dated files right in those folders match. A `CLAUDE.md` or `AGENTS.md` put there, which an agent obeys, does not.

## What stays on the list, and why

- **Every crate's source.** All of `brain` runs as the person, with their files. Even a file that only sorts or counts can gain a delete in its next change, and its path would not say so. Crates nothing calls yet (`brain-serve`, `brain-release`, `brain-relay`) hold access and signing rules.
- **Every test.** One file mixes subjects: `search.rs` and `latest.rs` in `brain-index` test ranking and also that a private note is never shown.
- **Public pages** (`README.md`, `docs/*.md`). They give commands to paste, or say what brain reads, sends, keeps and deletes.
- **What agents and checks obey:** `CLAUDE.md`, `ARCHITECTURE.md`, `processes`, each `CONTEXT.md`, `.github`, `.githooks`, `scripts`, `.config`, `brain-repo-rules`. `docs/omit/speed` too, since its reports argue for changes to the checks, this one included.
- **What ships or installs:** `pkg`, `mcpb`, `plugin`, `plugin-agy`, `plugins`, the Cargo files, the licence and notice.

## The last 50

The 50 newest merge commits on main, #437 back to #239, each compared with its first parent. 49 need the label.

| No label | What it changed, read by hand |
|---|---|
| #400 | Added three files, 557 lines: the work graph's design, its shared second phase and the plan for phase 1a. No code. Right to pass. |

The nearest misses, each still needing the label:

- **Seven changed tests alone:** #466, #455, #354, #334, #294, #291, #288. They fix tests that could fail by timing, date or chance, and #334 also makes a failure say why. Listing every crate's `tests/it` would make the count 8 of 50, and would also let a pull request remove a privacy or delete test unlabelled.
- **Two changed public pages alone:** #441 (how to type the install lines) and #399 (install, connections and other tools).

## What a path check cannot see

- **What a change says.** A plan can hold a client's name, a wrong ruling on consent, or a command an agent runs before any pull request exists. If that is a doubt too many, take the plans and specs off the list: the count is then 0 of 50.
- **Whether a safe path is still a plain file.** A link or a program named like a plan passes.
- **A later use.** If code or CI starts to read a listed folder, the list must change with it.
- **Which copy runs.** A pull request could bring its own script and list. The check never clears a change to itself, but whoever wires it in must run main's copy.
- **Renames from GitHub's file list.** The caller must pass `previous_filename` too. With a base and a head the script finds both.

## Vision

Principle 4: this is about the checks, not a feature, so it serves none directly and bends none.

## For the owner to decide

At 1 in 50 this saves almost no labels. The gain is in the tests, and a path cannot tell a timing fix from a removed guard.
