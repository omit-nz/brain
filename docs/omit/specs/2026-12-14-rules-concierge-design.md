# Rules concierge: a rule written as a note becomes a check that runs, is measured and can be tuned

Status: design, 14 Dec 2026. Nothing here is built. This spec holds only what brain itself does.

## Intent

People write rules down: how a message is worded, what must be true before something is sent, a limit on a count. A rule left as a note only works when someone remembers it. A rule that is code works every time, but nobody can see whether it is any good.

brain reads the notes the person marked as rules, builds a check for each rule that a check can hold, keeps how each check does (fired, missed, wrongly fired), proposes a better one when the numbers say so, and lets the person switch each on or off. A rule that is judgement stays a note, and brain says so instead of pretending.

## Vision

- **1, joins what the person already uses.** The rules are the notes they already have, marked `kind: rule` as brain already reads it. No new place to write rules.
- **2, never in the way.** A check adds no wait to a hook: it is a pattern test over text already in hand, inside the 250 ms the hook already has, and a check that cannot finish says nothing. It speaks only when it fires.
- **3, no commands.** The normal path is one agent tool (list, turn on, turn off, show how a check does, accept a proposal). A command may exist for tests.
- **4, make it work, then right, then fast.** Part 1 ships checks in shadow with their numbers. Proposals and refusing come after the numbers exist.
- **5, local first, nothing written into notes brain did not create.** brain edits no rule note. A check lives in brain's own store and names its note by id and a hash of its words.
- **6, consent.** A check starts in shadow (it logs, never acts). Going live, and every proposed change, waits for the person's yes. A refusal only ever stops an action the person's own rule names.
- **7, a recall regression is a top bug.** A check never touches search. Its own gate is the same idea: each check carries the cases its rule gave, and a tuned check must keep every one.
- **8, say only what a release does.** The README lists the tool as planned until a release holds it.
- **9, model agnostic.** A check is a data record and a pattern test, no model at run time. A model may help draft a check from a note; the person confirms it, and a note tagged no-ai is never given to one (it can still hold a check written by hand).
- **Bends nothing.**

## What exists (read on origin/main 3de68288)

- Reflexes decide at four hook points (`Point` in `crates/brain-reflex/src/lib.rs:27`: session start, prompt, stop, session end) and every one ships in shadow (`REGISTRY`, `lib.rs:138`; `Stage` at `lib.rs:68`). Every run is traced and a verdict row is kept (`store.rs:80`).
- The hook has a 250 ms budget and says nothing past it (`crates/brain/src/hook.rs:25`). A `post-write` hook checks a note after it is saved and never refuses (`docs/specs/write-guards.md`).
- A note's `kind` is `knowledge`, `rule` or `history`; `rule` is already read (`docs/specs/write-guards.md`, the kind check).
- Nothing records that a verdict was right or wrong: the verdict store has no label (`crates/brain-reflex/migrations/0001_verdicts.sql`). There is no hook before a tool runs, so nothing can refuse an action today.
- The tool list is pinned by a test (`crates/brain/tests/it/mcp.rs:232`).

## Goals

1. brain finds the rule notes and, for each, says one of: **checkable** (it made a check), **needs a word from the person** (it drafted a check and asks), or **judgement** (no check, and why in one line).
2. A check has one shape, read from data and not from code per rule: where it looks (a hook point, or a tool before it runs), what it matches (a pattern over a named piece of text, a count against a limit, a clock against a time, a thing that must already be true), what it does (say a line, or refuse), and the cases it must keep.
3. Each check carries numbers: times it fired, times it was shown to be wrong (false alarm), times the rule was broken and it stayed quiet (miss), last fired.
4. brain proposes a change from those numbers, and applies it only on a yes.
5. The person can see every check, turn each on or off, and see why one fired.

## Design

**One store, one shape.** A `checks` table in brain's own store: id, the rule note's id and hash of its words, the check as data, stage (shadow, live, off), version. Editing a rule note changes its hash: the check goes to shadow and brain asks once whether it still says the same. Deleting the note retires the check.

**The shape holds the families a first set of rule lines fell into** (about two hundred lines from the author's own rules files, read once, roughly a third checkable): a pattern over text a person or an AI writes (a character, a word, a format), a precondition before an action (this must be true or present first), a limit (a count, a free amount), a clock match, and a thing that must not be repeated. One matcher per family, no per-rule code. A rule none of these hold is judgement. Domain words stay out of the engine; the data names the text and the action.

**Where it runs.** On the existing hook points through the reflex engine, so tracing and replay come free. A refusal needs a new point, a hook before a tool runs, registered by `brain connect` the way the others are. Until that point exists a check can say and log but not refuse. Refusing is its own slice.

**Metrics.** Fires come from the verdict rows. False alarms and misses are labels, a new small table: the person or the AI marks a fire wrong, or reports a broken rule the check missed (the same gesture as `report_miss`). A label names the check and its version, so a tuned check starts its numbers clean and the old ones stay readable.

**Tuning.** Each check keeps its cases (the rule note's own examples, plus every labelled fire and miss). A proposal is a changed pattern or limit that passes all of them and fixes at least one labelled case, shown as before and after on those cases. Three kinds only: loosen after false alarms, tighten after misses, retire after a long run with no fire and no miss. Nothing applies without a yes.

**The tool.** One new agent tool, `rules`: list (what each rule became and how it does), show one check, turn on, turn off, accept or refuse a proposal. It is the 22nd tool, so the pinned list test changes with it. A portal view of the same data is a later slice.

## Non-goals

- A model deciding at run time whether a rule was broken. That is judgement and stays a note.
- Rewriting a rule note, or writing a new one. brain proposes check changes, never edits a person's words.
- Refusing an action in part 1.
- A rule language for people to learn. The check shape is brain's; people write sentences.

## Slices

1. Read rule notes, classify (checkable, needs a word, judgement), build checks in shadow for the pattern and limit families, the `checks` and labels tables, the `rules` tool with list, show, on and off. Gate: on the first set, brain's three-way split agrees with the author's own on every line; no fire on a case the author marked fine.
2. Numbers and tuning: labels from the person and the AI, proposals, the cases gate.
3. The hook before a tool runs, and refusing, with the person's yes to go live per check.
4. Portal view.

Each slice ships with tests that fail on the old behaviour. Slice 1 is the build; 2 to 4 wait for its numbers.

## Open calls for the maintainer

1. Where a rule note marks itself checkable by hand (a front matter key naming the pattern) as well as by brain's draft: both, or draft only. Recommended: both; hand-written is the only way for a no-ai note.
2. Whether a check may refuse in the first release that has the new hook, or only say. Recommended: say only in that release, refuse in the next.
3. Whether the labels (a fire was wrong, a rule was missed) are shared with `report_miss`, which is about notes, or a separate gesture. Recommended: separate, one word each, since the subject is a rule and not an answer.
