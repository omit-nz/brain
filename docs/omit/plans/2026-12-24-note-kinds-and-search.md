# Note Kinds and Search by Kind Implementation Plan

> **For agentic workers:** work task by task, each test seen failing before its code. Steps use checkbox (`- [ ]`) syntax.

**Goal:** a person asks "what have we decided about suppliers?" or "have we tried this before?" and their AI gets those notes alone.

**Shape:** two more values of a note's `kind`, `decision` and `did_not_work`; one nullable column in the index; a kind filter on the lanes of a search, and on nothing after them. Lines cited are at `3e94022`.

## Vision

Serves, quoted from `VISION.md`:

- **3, No commands for the person.** "A feature passes when its normal path is an agent tool". `capture` and `search_my_brain` are the path; `--kind` is for power users and tests.
- **5, Local first.** "A feature passes when no file the person made is changed without their say". Only a new capture carries a new kind. No existing note is given one, by a pass or by a model.
- **7, A recall regression is a top bug.** "A feature passes when it leaves search answering at least what it did, shown by the search test set". A search with no kind runs the same SQL as today; Task 4 proves it.
- **8, Say only what a release does.** The reply says when notes with no kind were left out, and logs no gap it did not find.

Bends **2, Never in the way**, once: the first pass after the update reads every note again (`RULES` goes up). Vectors are kept by text, so nothing is embedded again.

## Decisions

- **`decision` is something that was decided.** A question still open is not one, and no text here calls it one. `did_not_work` is something tried that failed.
- **The kind filter picks the hits, never the marks.** Overtaken marks are read from the unfiltered view, and the note that overtakes a hit is listed above it whatever its kind, shown with its own kind. So a decision replaced by a rule never looks current.
- **A note with no kind reads as knowledge**, as it does today, so `knowledge` includes it. Any choice without `knowledge` leaves it out, and the reply says so when the searched view holds one.
- **A search by kind logs no gap.** Its miss says nothing about the notes it skipped, and the hourly recheck asks without a kind. It still counts as a question.
- **A search by kind leaves past sessions out**: they have no kind.
- **An empty `kinds` is no filter.** `search_company` takes no `kinds`.
- **`older_than` stays a comparison among the hits.** Only declared marks cross kinds.

## Constraints

- `notes` is never rebuilt: `notes_content` and `links` cascade from it, and its `kind` CHECK allows three words. The new column has no CHECK, so a later kind needs no migration.
- `CODING_STANDARDS.md`, the last released daemon: it refuses an index holding a step it does not know (Task 1 tests it). One already holding the index open can write `kind` and not the new column; once it has read every note it also writes its own older `RULES`, so the next new pass reads them all again (Task 1 tests that too). To it, a new kind in a note reads as knowledge.
- Every spelling is `did_not_work`: file, tool, command, JSON.
- No new dependency. Commits are `feat(...)`, no attribution, made-up examples only.

**Run a test:** `scripts/test.sh -p <crate> <name>`. The full suite is Task 4.

---

### Task 1: The kinds, and the column that holds them

**Files:**
- Create: `crates/brain-index/migrations/index2/0005_kind_said.sql`, `crates/brain-index/tests/it/kinds.rs` (add `mod kinds;` to `tests/it/main.rs`)
- Modify: `crates/brain-note/src/note.rs`, `crates/brain-note/src/guard.rs:270-276`, `crates/brain-note/src/disclosure.rs:543`, `crates/brain-index/src/db.rs:43-60`, `crates/brain-index/src/reindex.rs:1057-1110`, `crates/brain-index/src/lib.rs` (`lookup`, `shown`, `DUE_SQL`), `crates/brain-index/src/search.rs:317` (`hydrate_select`), `crates/brain/src/post_write.rs:149`, `crates/brain-repo-rules/tests/rules.rs:1834` (`RULE_PIN`), `docs/specs/write-guards.md:24`
- Test: `crates/brain-note/tests/it/main.rs`, `crates/brain-note/tests/it/guard.rs`, `crates/brain/tests/it/post_write.rs:127`

**Interfaces:**

```rust
// brain-note
pub enum Kind { Knowledge, Rule, History, Decision, DidNotWork }
impl Kind {
    pub const ALL: [Kind; 5];                  // in the order above
    pub fn named(v: &str) -> Option<Kind>;     // the five words, exactly
    pub fn parse(v: &str) -> Kind;             // named, else Knowledge
}
pub struct Note { /* .. */ pub typed: bool }   // the file's kind is one of the five
pub const RULES: u32 = 16;
```

```sql
-- The kind a note's file names, when it is one brain knows; NULL when it names none. `kind` keeps
-- its CHECK, which only a rebuild of `notes` could change, and holds 'knowledge' for a newer kind.
ALTER TABLE notes ADD COLUMN kind_said TEXT;
```

`index_row` writes `kind_said` (`n.typed.then(|| n.kind.as_str())`), in the upsert's `DO UPDATE` too, and `'knowledge'` in `kind` for the two new kinds. Each of the four readers selects `COALESCE(kind_said, kind)`, through one const. `RULE_PIN` takes 16 and keeps its hash. The guard asks `Kind::named`; its message ends "is not knowledge, rule, history, decision or did_not_work. Use one of the five."

- [ ] **Step 1: failing tests.**
  - `brain-note`: `the_new_kinds_are_read_and_an_unknown_one_is_not_typed`: `decision` and `did_not_work` parse and are typed; `kind: rule` is typed; no kind, `kind:` and `kind: web` are knowledge and not typed; `did-not-work` is not a kind.
  - `brain-note`: `the_new_kinds_are_no_finding` in `guard.rs`, beside the `kind: web` case, which still is one.
  - `kinds.rs`: `an_index_from_before_kinds_keeps_every_row`: build at `INDEX_MIGRATIONS.first(4)` with a note, its `notes_content` and a link, open with all steps: all three rows are there and `kind_said` is NULL.
  - `kinds.rs`: `a_brain_from_before_kinds_refuses_the_index_that_has_them`: as `stems.rs:74`, with `first(4)`.
  - `kinds.rs`: `each_kind_is_stored_and_read_back`: one note per kind and one with none; `lookup` gives each its kind, and `kind_said` is NULL for the last alone.
  - `kinds.rs`: `a_pass_by_an_older_brain_is_read_again`: after a pass set `kind_said` to a wrong value and `meta.rules` to `15` by SQL; the next pass puts it right.
- [ ] **Step 2: run them red, write the code, run them green.** `scripts/test.sh -p brain-note` and `scripts/test.sh -p brain-index kinds::`
- [ ] **Step 3:** correct the wording in the `post_write.rs` test, then `scripts/test.sh -p brain post_write::` and `scripts/test.sh -p brain-repo-rules`. Commit `feat(index): read and store the decision and did_not_work kinds`.

### Task 2: The filter, and the marks it must not hide

**Files:**
- Modify: `crates/brain-index/src/search.rs`, `crates/brain-index/src/lib.rs` (`with_store`, `Index`), `crates/brain-serve/src/built.rs:226` (a test's `Found`)
- Test: `crates/brain-index/tests/it/search.rs`, `crates/brain-index/tests/it/kinds.rs`

**Interfaces:**

```rust
pub struct Found { /* .. */
    /// Notes with no kind were in the view and the kinds asked for left them out.
    pub untyped_left_out: bool,
}
/// What the lanes read: `config(q)`, held to the kinds the query asks for.
fn lanes(q: &Query<'_>) -> &'static FtsConfig;
```

`FtsConfig` takes only `&'static str`, so the kinds cannot be written into its SQL. Do as `hidden` does (`caller_view.rs`): register a scalar `asked_kind(kind)` over a set of kinds the `Index` holds, set at the start of each search, not marked deterministic. `lanes` returns `config(q)` itself when `q.kinds` is `None`, else one of four more constants whose items add `AND asked_kind(COALESCE(kind_said, kind))`.

- `judged` reads `lanes(q)` throughout: words, vectors, the walk, hydration, and `matching_among` over its pool.
- `newer_first` and `mark_overtaken` keep `config(q)`. The first needs it because its "too common" share is of the whole view.
- `hits` drops its own kind check (`:929`): its `items` decide. That is what lets `mark_overtaken` add an overtaking note of another kind.
- `untyped_left_out` is false unless kinds are given without `Knowledge`; then it is whether `config(q)`'s items hold a row with `kind_said IS NULL AND kind = 'knowledge'`. Reading the scope's own view, a shared search says nothing of a private note.

- [ ] **Step 1: failing tests.**
  - `search.rs`: `other_kinds_never_crowd_a_decision_out_of_search`: 220 untyped notes and one weaker `decision` note on one subject, as `a_busy_room_never_crowds_a_note_out_of_search`, with and without `Concepts`; asked for decisions, only that note comes back.
  - `kinds.rs`: `a_decision_replaced_by_another_kind_is_still_marked`: an old `decision`; a `rule`, then in a second run an untyped note, that names it in `corrects:` and shares no word with the question. Asked for decisions: the replacing note first, `added`, with its own kind, then the decision with `overtaken_by`.
  - `kinds.rs`: `a_replaced_note_is_marked_the_same_with_and_without_a_kind`: `overtaken_by` of the decision is equal in both searches.
  - `kinds.rs`: `untyped_notes_left_out_are_said`: true for `[Decision]` beside an untyped note; false for `None`, for `[Decision, Knowledge]`, and when every note has a kind.
  - `kinds.rs`: `knowledge_includes_a_note_with_no_kind`.
  - `kinds.rs`: `a_shared_search_says_nothing_of_a_private_untyped_note`.
- [ ] **Step 2: run them red, write the code, run them green.** The unit test `a_pool_is_hydrated_in_its_order_without_what_the_view_leaves_out` now loops over the eight configs, with no kind check in `one_by_one`. `scripts/test.sh -p brain-index` and `scripts/test.sh -p brain-serve`
- [ ] **Step 3: mutation.** Point `mark_overtaken` at `lanes(q)`: both mark tests must fail. Undo it. Commit `feat(index): filter a search by kind before its pool is cut`.

### Task 3: The tools and the command

**Files:**
- Modify: `crates/brain/src/mcp.rs` (`due_reply:249`, `MySearchArgs`, `KindArg:702`, `CaptureArgs:717`, `Call::search`, `search_my_brain`, `search_company`, `capture`), `crates/brain/src/cli.rs` (`SearchArgs:318`, `KindArg:774`, `search`), `crates/brain/src/usage.rs:100`, `docs/commands.md:9`, `ARCHITECTURE.md:12`
- Test: `crates/brain/tests/it/mcp.rs`, `capture.rs`, `gaps.rs`

**Interfaces:**

```rust
// MySearchArgs, beside include_rooms
/// Only notes saved as these kinds: decision for what was decided, did_not_work for what was
/// already tried. Notes with no kind are then left out, so give it only when they ask for one.
#[serde(default, skip_serializing_if = "Option::is_none")]
kinds: Option<Vec<KindArg>>,
// brain search: --kind <KIND>, given again for more
#[arg(long = "kind", value_enum)]
kinds: Vec<KindArg>,
// `narrowed`: a kind was asked for, so a miss is counted as a question and logged as no gap
pub fn searched(data, clock, door, query, found, narrowed: bool, ms) -> Option<Asked>;
```

Both `KindArg` enums gain `Decision` and `DidNotWork` and are named in snake case: `#[serde(rename_all = "snake_case")]` and `#[value(rename_all = "snake_case")]`. The three old words do not change, and `brain add --kind` gains the two. `capture`'s `kind` text adds "decision (something that was decided, and why; never a question still open) or did_not_work (something tried that failed, and why)". `due_reply` counts over `Kind::ALL`.

What is said:

| When | Tool | Command |
|---|---|---|
| nothing found by kind | `No note saved as decision answers this.`, kinds joined by ` or ` | `no note saved as decision answers this` |
| `untyped_left_out`, on the line after the opening one | `Notes with no kind were left out; search without kinds to include them.` | the same with `without --kind`; in `--json`, `"untyped_left_out"`, a key present only when a kind was given |

- [ ] **Step 1: failing tests.**
  - `mcp.rs`: `capture_takes_the_new_kinds_by_their_own_names`: each lands in the file as `kind: decision` and `kind: did_not_work`; `didnotwork` is a tool error; the tool list names the five.
  - `mcp.rs`: `search_by_kind_returns_only_that_kind_and_says_what_it_left_out`: a decision, a failed attempt and an untyped note about one made-up supplier. `["decision"]` gives the first alone and the line; no `kinds` and `[]` give all three and no line.
  - `mcp.rs`: `a_search_by_kind_shows_the_note_that_replaced_a_decision`: the reply holds `overtaken_by` and the replacing rule.
  - `mcp.rs`: `a_search_by_kind_that_finds_nothing_logs_no_gap`: the new opening line, no "logged as a gap", and `brain gaps --json` is empty.
  - `mcp.rs`: `a_search_by_kind_leaves_past_sessions_out`, on `one_session()`.
  - `mcp.rs`: `due_counts_the_new_kinds`.
  - `mcp.rs`: `search_leaves_room_posts_out_unless_asked` expects `["include_rooms", "kinds", "limit", "query"]`; `search_company`'s list does not change.
  - `capture.rs`: `a_correction_keeps_the_title_and_kind_of_what_it_corrects` gains a `decision` target.
  - `gaps.rs`: `search_by_kind_from_the_command_line`: `--kind decision --kind did_not_work` gives both; `--json` holds `untyped_left_out` with a kind and not without; no gap is logged.
- [ ] **Step 2: run them red, write the code, run them green.** `scripts/test.sh -p brain mcp::`, then `capture::`, `gaps::` and `usage::`
- [ ] **Step 3: docs.** `docs/commands.md` says "From the next release" of `--kind`. `ARCHITECTURE.md` gains two sentences: the filter is on the lanes, and marks are read without it. Commit `feat(search): capture and search decisions and what did not work`.

### Task 4: Recall check and the whole suite

The labelled cases are private and stay on the maintainer's machine, so Step 1 runs there and only case ids and results are reported.

- [ ] **Step 1: the search test set, no kind given.** Compare with the commit this branch left main at, not the last release, so only this change is measured:

```sh
base=$(git merge-base origin/main HEAD)
git worktree add ../brain-base "$base"
(cd ../brain-base && cargo build --release -p brain)
cargo build --release -p brain
scripts/eval-search.py <cases.jsonl> --candidate target/release/brain \
  --last ../brain-base/target/release/brain --check-ranking-parity
```

  Expected: exit 0 and `parity: N/N`. Any difference blocks the merge.
- [ ] **Step 2: search by kind.** The set has no typed notes and its cases hold no kind, so recall there is held by Task 2's crowding and mark tests. The first real miss by kind becomes a case; that change to `eval-search.py` is made then.
- [ ] **Step 3: everything.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/test.sh --workspace`, `python3 -I scripts/eval-search.test.py`, `sh scripts/no-dashes.sh`

## Live check

- [after merge: maintainer] A fresh session asked "what have we decided about X?" passes `kinds`, and one asked a plain question does not, over 3 runs each. Record how many did.

## Not built

- Kinds on room posts, `replaces`, `about` and `rests_on`: later pieces.
- Giving old notes a kind, by guess or by asking.
- `kinds` on `search_company`; its scope already works from `brain search --shared-only --kind`.
