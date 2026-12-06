# Knowledge service slice 2: brain-serve takes a release and answers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A library that takes a signed release, builds it in a folder of its own while the current one answers, switches, and answers a question with passages that are word for word from one release.

**Architecture:** A new crate `brain-serve` above `brain-release` and `brain-index`. Each release is cut into one Markdown file a passage, indexed and searched by `brain_index` as any vault is. The release on disk is the truth: the passage map is cut again from it at start, after its signature is checked again.

**Tech Stack:** Rust 2024, brain-index, brain-release, brain-note, brain-platform, tokenizers 0.21 (in the lockfile through `ll-core`).

**Spec:** `docs/omit/specs/2026-12-06-knowledge-service-design.md`

## Global Constraints

- "Which passages answer is decided by `brain_index`'s search." (spec:47)
  Guard: ruling: `brain-serve` holds no ranking; the reviewer reads every path from a question to a reply.
- "Questions are answered wholly from one release." (spec:165)
  Guard: test: `questions_across_a_switch_each_match_one_release`
- "A build that fails changes nothing that is served." (spec:165)
  Guard: test: `a_failed_build_changes_nothing`
- "At start the service verifies the saved release's signature again before serving what was built from it." (spec:167)
  Guard: test: `a_restart_checks_the_saved_release_again`
- "A passage with its title and heading is at most 380 tokens of the embedding model's tokenizer, and a question at most 120, so the two fit the 512 the models read." (spec:122)
  - passage bound: `brain_release::cut` is given the real tokenizer's count. Guard: test: `a_taken_release_answers_with_its_own_words`
  - question bound. Guard: test: `a_question_or_limit_out_of_range_is_refused`
  - the cross-encoder reads both whole. Guard: test: `the_cross_encoder_reads_a_full_passage_beside_a_full_question`
- Public repo: no client names, prices or local paths in code, tests or commits.
  Guard: cannot be tested without listing the names in the repo; the PR range is read before each push.

Codebase care:
- Layering: `ARCHITECTURE.md`, Layers. `brain-serve` goes after `brain-release` in `LAYERS`.
- Patterns: every write through `brain_platform::fs` (`create_dir_private`, `write_atomic`, `replace_file`, `remove_any`); the day and the time come from the caller, never a clock read; an index is made as `writer_index` in `crates/brain/src/daemon.rs` makes one (`upgrade::ready`, then `Index::open`); vectors move as `build_index` in `crates/brain-index/src/upgrade.rs` moves them, and set `embedded` and `meta('model')` as it does (`reindex.rs` `index_row` reads both). `upgrade::ready` over a folder runs the first pass, so it runs over a vault with no notes yet; the passages are written after it and read by `reindex`. One process owns each build folder (`ready` assumes the `writer.lock` holder).
- Invariants: Nothing is served that did not pass `brain_release::check` or `accept` in this process, from the bytes on disk: a tampered folder answering. Binds: T3, T4. The passage map and the index come from one release: an answer quoting words of another. Binds: T3, T4. No question is written to disk or a log: Binds: T3.
- Registry classes: duplicated-knowledge (the passage file's name and its place in the cut are one function; T3), repeat-not-idempotent (the release served, sent again, is current and builds nothing; T4), masked-impossible-state (an unjudged search is an error, never an empty answer; T3), speculative-abstraction (the embedder and token counter are passed in because their real forms are model files; T2, T3).
- Docs that move: `ARCHITECTURE.md` (T3).

## Review Focus

- A release of no notes (publish off): held, and nothing answers (T4).
- A passage whose heading holds a quote mark or `: `: its title is indexed and returned as cut (T3).
- Two notes with the same bytes: each answers under its own path (T3).
- A leftover build folder from a killed process: cleared and built again, never served as it stands (T4).
- A saved release under a key or id that is no longer configured: not served, and the first release under the new ones is taken (T4).

## Second executor

none

## Not Built

- A binary, settings file, routes, tokens, the cap, pending builds as 202: slice 3, which is where a command has a caller.
- Day counts and logs: slice 3.
- Starting only when both models are present (spec:151): slice 3, with the binary; `open` here takes the models it is given.

## Live check

- [after merge: the knowledge service lane] On a Mac with the models fetched, `brain_index::embed::tokens` counts a 380 token passage and the embedding model reads its last word.

## Handoffs

none

## Library contract

| question | answer | library file:line |
|---|---|---|
| Does the cross-encoder truncate a pair | at 512 tokens, silently | `ll-core` `rerank.rs:56-59` |
| Does a tokenizer loaded from the model's file truncate | read the file's own `truncation` setting; the counter turns it off | `tokenizers` `Tokenizer::with_truncation` |
| What if the cross-encoder cannot load or scores nothing | `rerank` returns no results, or panics on a missing runtime; `Index::search` errors first without a runtime and reports `reranked: false` on no scores | `crates/brain-index/src/search.rs` (`search_remembering`, `judged`) |

Rulings where the spec is silent:
- FOR THE CHIEF, a conflict inside the spec: spec:167 says a restart serves nothing that does not verify, spec:94 says a key or id change serves what it has until the first release under them. This plan follows spec:167: a saved release that does not verify under the configured key and id is not served (`ask` is `NoRelease`), and the next release under them is taken as a first release. `Settings` are fixed at `open`, so a change takes effect at the next `open`; there is no channel to say so beyond `open` returning the state (`Service::serving() -> Option<u64>`).
- A `served.json` that is corrupt or does not verify leaves the manifests in `manifests/` as the record: `take` refuses a release numbered at or below the highest manifest kept, so a damaged file does not reopen a replay.
- The limit 1 to 10 and a question over 120 tokens are spec:152 and spec:161 (400); the service refuses them itself so every door gets the same refusal. Not a ruling.

---

### Task 1: vectors from another index

**Files:**
- Modify: `crates/brain-index/src/upgrade.rs` or a method beside `Index` in `crates/brain-index/src/embed.rs`
- Test: `crates/brain-index/tests/it/embed.rs`

**Interfaces:**
- Produces: `impl Index { pub fn take_vectors(&mut self, data: &Path, model: &str) -> anyhow::Result<usize> }`: after this index's pass has read its notes, copies the vectors of this `RECIPE` from the index in the data folder `data` whose `text_hash` some row here holds (so a vector for a retired passage is never carried over: spec:165), ignoring ones held, and marks those rows `embedded`. Returns how many.

- [ ] **Step 1: Write the failing tests** (add a crate-level stub of `take_vectors` first so the test compiles and fails on its assertion). `vectors_taken_from_another_index_are_not_made_again`: index a vault of two notes and embed with `HashEmbedder`; in a second data folder over a copy of the vault with one note edited, `reindex`, then `take_vectors` from the first, then `embed_pending`: `done == 1`, `pending == 0`. `a_retired_vector_is_not_taken`: the edited note's old vector is absent from the second index.
- [ ] **Step 2: Run** `scripts/test.sh -p brain-index vectors_taken`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** over `db::open_read_only` on `data.join(files::INDEX)`, inserting `model, recipe, text_hash, data, used` for the hashes in this index, then setting `embedded` as `index_row` reads it (`reindex.rs:1040-1045`) and `meta('model')` as `build_index` sets it (`upgrade.rs:311-322`).
- [ ] **Step 4: Run** `scripts/test.sh -p brain-index`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: take vectors over from another index`

### Task 2: the token counter

**Files:**
- Modify: `crates/brain-index/src/embed.rs`, `crates/brain-index/Cargo.toml`, `Cargo.toml`, `Cargo.lock`
- Test: `crates/brain-index/src/embed.rs` (a unit test over the counting function with a tokenizer built in the test)

**Interfaces:**
- Produces: `pub fn token_counter(tokenizer: &Path) -> anyhow::Result<Box<dyn Fn(&str) -> usize + Send + Sync>>`: the count without special tokens, truncation off. `pub fn tokens() -> anyhow::Result<...>` is `token_counter` over `ensure_model()?.1`.

- [ ] **Step 1: Write the failing test** `a_counter_counts_past_the_models_window`: write a small WordLevel tokenizer JSON with `truncation` set to 4 into a temp file; counting ten known words gives 10.
- [ ] **Step 2: Run** `scripts/test.sh -p brain-index a_counter_counts`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** with `tokenizers::Tokenizer::from_file`, `with_truncation(None)`, `with_padding(None)` (the pinned `tokenizer.json` sets neither; ll-core does the same, `ll-core` rerank.rs:56-59), `encode(text, false)`. The dependency is `tokenizers = { version = "0.21", default-features = false, features = ["fancy-regex"] }` as `ll-core` has it, so the lock gains no onig or indicatif and `--locked` holds. A text the tokenizer refuses counts as `usize::MAX`, so it is never served uncut.
- [ ] **Step 4: Run** `scripts/test.sh -p brain-index`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: count tokens as the embedding model does`

### Task 3: one release built and asked

**Files:**
- Create: `crates/brain-serve/Cargo.toml`, `crates/brain-serve/src/lib.rs`, `crates/brain-serve/src/built.rs`, `crates/brain-serve/tests/it/main.rs`, `crates/brain-serve/tests/it/answers.rs`
- Modify: `Cargo.lock`, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), `ARCHITECTURE.md`

**Interfaces:**
- Consumes: `take_vectors`, `brain_release::{cut, Verified, PASSAGE_TOKENS}`.
- Produces:

```rust
pub const QUESTION_TOKENS: usize = 120;
pub struct Models {
    pub embedder: Box<dyn EmbeddingProvider + Send + Sync>,
    pub tokens: Box<dyn Fn(&str) -> usize + Send + Sync>,
}
/// One release, built: its passages indexed in a folder of its own.
pub struct Built { .. }
impl Built {
    pub fn ask(&self, models: &Models, question: &str, limit: usize, today: Date) -> Result<Answer, Refused>;
}
/// `from` is the data folder of an earlier build whose vectors are taken over (never the folder being built).
pub fn build(folder: &Path, release: Verified, models: &Models, from: Option<&Path>, now: Timestamp) -> anyhow::Result<Built>;
pub struct Answer { pub number: u64, pub approved_at: Timestamp, pub answered: bool, pub passages: Vec<Served> }
pub struct Served { pub note: String, pub title: String, pub heading: String, pub text: String, pub note_sha256: String, pub approved_at: Timestamp }
#[derive(Debug, thiserror::Error)]
pub enum Refused { NoRelease, Question, Limit, Unjudged, Failed(#[from] anyhow::Error) } // named `AskRefused` where `brain_release::Refused` is also in scope
```

`build` clears `folder`, makes the index in `data/` over the still empty `notes/` as `writer_index` does (`upgrade::ready`, then `Index::open`), writes `notes/<n>.md` (frontmatter `title:` the passage's headline, double-quoted with `\` and `"` escaped, then its text) for the n-th passage over the notes in path order, runs one pass (`reindex`), takes vectors from `from`, embeds until nothing is pending, and fails when the embedder stopped, any note failed (`Reindexed.skipped`), or the notes indexed are not the passages cut. `Refused::Failed` carries a message that never holds the question.

- [ ] **Step 1: Write the failing tests** in `answers.rs`, with `HashEmbedder`, a word counter, a signed release made by `brain_release::sign`, and the real cross-encoder (as `crates/brain-index/tests/it/search.rs` uses it):
  - `a_taken_release_answers_with_its_own_words`: ask a question one passage plainly answers; `answered`, the first passage's `text` is a substring of that note, with its path, title, heading, sha and approved time; every returned passage has at most 380 tokens by the test's counter, which counts each word as two so it cannot pass as a word count; the fixture holds a section of over 380 words, so the cut had to split it.
  - `a_question_nothing_answers_is_not_answered`: `answered == false`, `passages` empty.
  - `a_headline_with_a_colon_and_quotes_comes_back_as_cut`: heading `Say "no": when`.
  - `two_notes_of_the_same_words_each_keep_their_path`.
  - `a_question_or_limit_out_of_range_is_refused`: 121 tokens → `Question`, 120 accepted; limit 0 and 11 → `Limit`, 1 and 10 accepted; blank question → `Question`.
  - `ask_order_and_paths_match_the_index_search`: the passages' order and paths equal `Index::search` over the same folder with the same query, and `found.near` is not in the answer.
  - `an_unjudged_search_is_refused` (unit test in `lib.rs` over the function that turns `Found` into an answer, with `reranked: false`).
  - `the_cross_encoder_reads_a_full_passage_beside_a_full_question`: `ll_core::rerank::rerank` of a 120 word question of one-token words against `headline\ntext` of 380 such words scores differently when the passage's last twelve words are replaced by an answer to the question.
- [ ] **Step 2: Add the crate skeleton** (`Cargo.toml`, an empty `lib.rs`, `LAYERS`), then run `scripts/test.sh -p brain-serve`. Expected: FAIL to compile on the missing items.
- [ ] **Step 3: Implement** `build` and the ask over `Query { kinds: None, scope: Scope::Mine, rerank: true, .. }`; `answered` is `found.reranked && !found.hits.is_empty()`; `found.near` is never read. A hit's path gives its passage.
- [ ] **Step 4: Run** `scripts/test.sh -p brain-serve -p brain-repo-rules`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: build a release into an index and answer from its passages`

### Task 4: take, switch and restart

**Files:**
- Modify: `crates/brain-serve/src/lib.rs`, `crates/brain-serve/tests/it/main.rs`
- Create: `crates/brain-serve/src/service.rs`, `crates/brain-serve/tests/it/switch.rs`

**Interfaces:**
- Produces:

```rust
pub struct Settings { pub folder: PathBuf, pub service: String, pub key: VerifyingKey }
pub struct Service { .. }
pub enum Taken { Current, Switched(u64), Building(u64) }
impl Service {
    /// Serves the saved release once its signature is checked again. Builds nothing pending.
    pub fn open(settings: Settings, models: Models, now: Timestamp) -> anyhow::Result<Service>;
    /// Accepts and saves a release, so a restart finishes it. One build at a time.
    pub fn take(&self, release: Release, now: Timestamp) -> Result<Taken, TakeError>;
    /// Builds and switches to a saved release not yet served, if there is one.
    pub fn finish(&self, now: Timestamp) -> anyhow::Result<Option<u64>>;
    pub fn ask(&self, question: &str, limit: usize, today: Date) -> Result<Answer, Refused>;
    pub fn serving(&self) -> Option<u64>;
}
/// `Busy { same }`: a build runs, and `same` says whether it is this release (a resend: answered as building, never a refusal, spec:158, 231).
pub enum TakeError { Refused(brain_release::Refused), Cut, Busy { same: bool }, Failed(anyhow::Error) }
```

`take` accepts, then cuts the release (a `TooLong` is `TakeError::Cut`, the 422 of spec:161), and only then saves `next.json`, so a release that cannot be cut is never retried at a start. Files in `folder`, in the order a switch writes them: `next.json` (the accepted release, saved), `builds/<hash>/`, `manifests/<number>-<hash>.json`, then `next.json` renamed over `served.json`, then every other folder in `builds/` removed. The served release is behind a `Mutex` (`Index` holds a rusqlite `Connection`, which is not `Sync`; the reranker session is behind one already); `ask` holds it for the whole search, so a switch waits for a question in flight and no answer spans two releases. `open` removes everything in `builds/` that is neither the served nor the next release's folder (a kill between the rename and the cleanup).

- [ ] **Step 1: Write the failing tests** in `switch.rs`:
  - `a_corrected_note_is_gone_after_the_switch`: after take of the edit, the old words are in no reply, only one folder is left in `builds/`, and both manifests are kept.
  - `unchanged_passages_keep_their_vectors`: an embedder counting the texts it is given; the second take embeds only the changed passage (and the question).
  - `the_release_served_sent_again_is_current`.
  - `a_release_that_does_not_verify_changes_nothing`: a changed byte → `TakeError::Refused(Signature)`, no `next.json`, the old answer stands.
  - `a_failed_build_changes_nothing`: an embedder that fails on the new release → error, old answer stands, `served.json` unchanged.
  - `a_restart_checks_the_saved_release_again`: reopen answers; with a byte of `served.json` changed, reopen holds no release and `ask` is `NoRelease`.
  - `a_build_cut_short_serves_the_old_release_then_finishes`: put a signed next release in `next.json` and a junk `builds/<its hash>/`; `open` answers from the old; `finish` → `Some(2)` and the new answers.
  - `a_release_of_no_notes_leaves_nothing_answered`.
  - `a_new_key_and_id_take_a_first_release`.
  - `a_release_that_cannot_be_cut_is_refused_and_not_saved`: a section no counter can cut → `TakeError::Cut`, no `next.json`.
  - `a_resend_of_the_release_being_built_is_building`: `Busy { same: true }` while it builds, `same: false` for another.
  - `a_corrupt_served_file_does_not_let_an_older_release_in`: after `served.json` is damaged and the service reopened, a release numbered at or below the highest kept manifest is refused.
  - `a_killed_switch_leaves_no_stale_build`: the old build folder left by a kill between the rename and the cleanup is swept at `open`.
  - `questions_across_a_switch_each_match_one_release`: threads ask in a loop while `take` switches; each answer's passages all come from the number it states.
- [ ] **Step 2: Run** `scripts/test.sh -p brain-serve`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** `service.rs`. `open` verifies with `brain_release::check` and builds into a new folder `builds/<hash>-<n>/` afresh, taking vectors from the existing build of the same release, then removes that one, so what is served was cut from bytes just checked.
- [ ] **Step 4: Run** `scripts/test.sh -p brain-serve`, then `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo fmt --all --check`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: take a release, build it beside the served one, and switch`
