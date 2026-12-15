# Rules concierge: a rule written as a note becomes a check that runs, is measured and can be tuned

Status: design, 14 Dec 2026. Nothing here is built. This spec holds only what brain itself does.

## Intent

People write rules down: how a message is worded, what must be true before something is sent, a limit on a count. A rule left as a note only works when someone remembers it. A rule that is code works every time, but nobody can see whether it is any good.

brain reads the notes the person marked as rules, builds a check for each rule that a check can hold, keeps how each check does (fired, missed, wrongly fired), proposes a better one when the numbers say so, and lets the person switch each on or off. A rule that is judgement stays a note, and brain says so instead of pretending.

## Vision

- **1, joins what the person already uses.** The rules are the notes they already have, marked `kind: rule`, a kind brain accepts today and no code yet acts on (imported feedback memories are saved as rules too). No new place to write rules.
- **2, never in the way.** A pattern or limit check adds no wait to a hook: it tests text already in hand inside the 250 ms the hook already has, and a check that cannot finish says nothing. A check that needs state (a count, a clock, a thing not repeated) reads it from one small local table and counts against the same budget; part 1 ships no stateful family until its read is measured inside the budget. It speaks only when it fires.
- **3, no commands.** The normal path is one agent tool (list, turn on, turn off, show how a check does, accept a proposal). A command may exist for tests.
- **4, make it work, then right, then fast.** Part 1 ships checks in shadow with their numbers. Proposals and refusing come after the numbers exist.
- **5, local first, nothing written into notes brain did not create.** brain edits no rule note. A check lives in `brain.db`, brain's own backed up store, and names its note by id and a hash of its words.
- **6, consent.** A check starts in shadow (it logs, never acts). Going live, and every proposed change, waits for the person's yes. A refusal only ever stops an action the person's own rule names: a check's match is never wider than its rule's own cases, and a tuned check that widens it needs the person's yes with the added cases shown.
- **7, a recall regression is a top bug.** A check never touches search. Its own gate is the same idea: each check carries the cases its rule gave, and a tuned check must keep every one. Keeping the cases proves nothing was lost, not that the match did not widen: a tuned check that matches more than the old one is shown to the person as added cases before it can apply.
- **8, say only what a release does.** The README lists the tool as planned (`docs/planned.md`) until a release holds it, and the README cli test runs with that edit.
- **9, model agnostic.** A check is a data record and a pattern test, no model at run time. A model may help draft a check from a note; the person confirms it, and a note tagged no-ai is never given to one (it can still hold a check written by hand). A fire on such a rule stores only the check id and the matched span's offsets, never the note's words, and its tuning cases never go to a model.
- **Bends little, and says so.** It adds one tool and one table. Part 3 adds a hook point, which changes the hook list that `ARCHITECTURE.md`, `docs/install.md` (it says five hooks for Claude Code and four for Antigravity) and the connect test name, as `docs/specs/write-guards.md` did for `post-write`. `ARCHITECTURE.md` also says `post-write` records nothing: a check at `post-write` writes counters, so that sentence changes with part 1.

## What exists (read on origin/main 5d272aed)

- Reflexes decide at four hook points (`Point` in `crates/brain-reflex/src/lib.rs:27`: session start, prompt, stop, session end) and a reflex ships in shadow or live (`Stage`, `lib.rs:68`); `REGISTRY` (`lib.rs:138`) is empty today, so no reflex runs yet. A run is traced and a verdict row is kept (`reflex_verdicts` in `cache.db`, `store.rs:21`); `prune` deletes an unlabelled row after 90 days (`RETENTION`, `store.rs:77`; `prune`, `store.rs:247`).
- The hook has a 250 ms budget and says nothing past it (`BUDGET`, `crates/brain/src/hook.rs:31`). A `post-write` hook checks a note after it is saved and never refuses; it is not a reflex and records no trace or verdict (`ARCHITECTURE.md:15`, `docs/specs/write-guards.md`). Codex gets the MCP server and no hooks; Antigravity's hook cannot add to a session (`ARCHITECTURE.md:15`).
- A note's `kind` is `knowledge`, `rule` or `history`; `rule` is accepted as a value by the kind check (`docs/specs/write-guards.md`) and used as a search filter (`kinds`, `crates/brain-index/src/search.rs:37`); nothing reads a rule note as a rule.
- A verdict row has a `right` or `wrong` label and `prune` keeps labelled rows (`store.rs:249`; `Verdicts::remove`, `store.rs:237`, deletes labelled or not), but no code sets one, and a rule that was broken with no fire has no row to label. There is no hook before a tool runs, so nothing can refuse an action today.
- The tool list is pinned by a test (`the_server_lists_the_twenty_one_tools`, `crates/brain/tests/it/mcp.rs:249`), and so is its read-only list.

## Container check

The cheaper path was weighed: a hand-written front matter check run by the existing `post-write` guard, with no table. It cannot hold a check on what the person types, a count or a clock, keeps no numbers and so cannot be tuned. It stays as open call 1's hand-written door into the same `checks` table, so there is one shape and not two.

## Goals

1. brain finds the rule notes and, for each, says one of: **checkable** (it made a check), **needs a word from the person** (it drafted a check and asks), or **judgement** (no check, and why in one line).
2. A check has one shape, read from data and not from code per rule: where it looks (a hook point, or a tool before it runs), what it matches (a pattern over a named piece of text, a count against a limit, a clock against a time, a thing that must already be true), what it does (say a line, or refuse), and the cases it must keep.
3. Each check carries numbers: times it fired, times it was shown to be wrong (false alarm), times the rule was broken and it stayed quiet (miss), last fired.
4. brain proposes a change from those numbers, and applies it only on a yes.
5. The person can see every check, turn each on or off, and see why one fired.

## Design

**One store, one shape.** A `checks` table in `brain.db`: id, the rule note's id and hash of its words, the check as data, stage (shadow, live, off), version. Editing a rule note changes its hash: the check goes to shadow and brain asks once whether it still says the same. Deleting the note retires the check.

**The shape holds the families a first set of rule lines fell into** (a recorded first set of about two hundred rule lines, roughly a third checkable; slice 1 commits it as a neutral fixture): a pattern over text a person or an AI writes (a character, a word, a format), a precondition before an action (this must be true or present first), a limit (a count, a free amount), a clock match, and a thing that must not be repeated. One matcher per family, no per-rule code. A rule none of these hold is judgement. Domain words stay out of the engine; the data names the text and the action.

**Where it runs.** Each family names its point. A check on what the person types or on a session's end runs as a reflex at the prompt, stop or session end point, so it is traced and replayed with the others. A check on text being written runs at `post-write`, which is not a reflex: it logs its own fire to the counters below. A refusal needs a new point, a hook before a tool runs, registered by `brain connect` the way the others are. Doors without hooks (Codex) run no checks; the `rules` tool still lists them and says so. Until the new point exists a check can say and log but not refuse. Refusing is its own slice.

**Metrics.** The counters live in `brain.db` (a check's fires, false alarms, misses and last fired, per version), because verdict rows expire after 90 days and sit in the unbacked up `cache.db`, so they cannot give "last fired" or "a long run". A fire writes a verdict row as well where it is a reflex, so replay still works. A false alarm labels that row `wrong` (the existing column); a miss, which has no row, is a counter increment with the quoted text kept only if the rule is not no-ai. The person or the AI gives either through the `rules` tool, a gesture of its own and not `report_miss`, whose subject is a search answer and whose store is `activity.db`. A count names the check and its version, so a tuned check starts clean and the old numbers stay readable.

**Tuning.** Each check keeps its cases (the rule note's own examples, plus every labelled fire and miss). A proposal is a changed pattern or limit that passes all of them and fixes at least one labelled case, shown as before and after on those cases. Three kinds only: loosen after false alarms, tighten after misses, retire after a long run with no fire and no miss. Nothing applies without a yes.

**The tool.** One new agent tool, `rules`: list (what each rule became and how it does), show one check, turn on, turn off, accept or refuse a proposal. It is the 22nd tool (the test at `mcp.rs:249` lists 21), so that test, its name and its read-only list (which needs a stance on `rules`) change with it. A portal view of the same data is a later slice.

## Non-goals

- A model deciding at run time whether a rule was broken. That is judgement and stays a note.
- Rewriting a rule note, or writing a new one. brain proposes check changes, never edits a person's words.
- Refusing an action in part 1.
- A rule language for people to learn. The check shape is brain's; people write sentences.

## Slices

1. Read rule notes, classify (checkable, needs a word, judgement), build checks in shadow for the pattern and limit families, the `checks` table and counters, the `rules` tool with list, show, on and off. Gate: on the committed first set, brain's three-way split equals the recorded split on every line (a line moved between checkable and judgement fails it), and no check fires on a line the set marks fine.
2. Numbers and tuning: labels from the person and the AI, proposals, the cases gate.
3. The hook before a tool runs, and refusing, with the person's yes to go live per check.
4. Portal view.

Each slice ships with tests that fail on the old behaviour. Slice 1 is the build; 2 to 4 wait for its numbers.

## Open calls for the maintainer

1. Where a rule note marks itself checkable by hand (a front matter key naming the pattern) as well as by brain's draft: both, or draft only. Recommended: both; hand-written is the only way for a no-ai note. Write-guards' rule table (`docs/specs/write-guards.md`) holds no rule against an unknown front matter key, so one is accepted; slice 1 pins that with a test.
2. Whether a check may refuse in the first release that has the new hook, or only say. Recommended: say only in that release, refuse in the next.
3. Whether the verdict gesture words (a fire was wrong, a rule was missed) read the same as `report_miss`. The store is separate either way; recommended: separate words too, since the subject is a rule and not an answer.
