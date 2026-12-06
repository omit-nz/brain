# Knowledge service slice 1: the signed release Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it; inside an omit run, the run's execute stage picks the skill) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A library that makes, signs and checks a release of approved notes and cuts a note into passages, and the one `no-ai` rule.

**Architecture:** A new crate `brain-release` above `brain-note`, with no files, network or clock: callers pass bytes, keys, times and a token counter. The `no-ai` rule lives in `brain-note`. The server, publishing and deployment are later slices.

**Tech Stack:** Rust 2024, ed25519-dalek, serde, serde_json, sha2, base64, jiff, thiserror (all already in the workspace lockfile).

**Spec:** `docs/omit/specs/2026-12-06-knowledge-service-design.md`

## Global Constraints

- "It is signed with the specialist's Ed25519 key, over the manifest's own bytes as sent." (spec:90)
  Guard: test: `one_changed_byte_anywhere_is_refused`
- "A passage's text is an exact slice of the approved note." (spec:122)
  Guard: test: `every_passage_is_a_slice_of_its_note_within_the_budget`
- `brain-release` depends only on crates below it and touches no file, network or clock.
  Guard: the existing layer, write and clock scans in `crates/brain-repo-rules/tests/source.rs`, with `brain-release` added to its layer list (Task 2).
- Public repo: no client names, prices or local paths in code, tests or commits.
  Guard: cannot be tested without listing the names in the repo; the PR range is read before each push.

Codebase care:
- Layering: `ARCHITECTURE.md`, Layers.
- Patterns: sign over the bytes as sent and verify before trusting anything inside, as `sign` and `accept` in `crates/brain-report/src/lib.rs` (URL-safe base64, `verify_strict`). Refusals are a `thiserror` enum.
- Invariants: A release is verified before any field of it is used. Prevents: a forged manifest steering paths or numbers. Binds: T2. The publisher and the server cut with one function. Prevents: passages the server cannot rebuild. Binds: T3. Doubt withholds. Prevents: a note marked `no-ai` leaving. Binds: T1.
- Registry classes: duplicated-knowledge (the passage headline and budget are each written once; T3), speculative-abstraction (the token counter is a function because its real implementation is a model file the library must not load; T3), masked-impossible-state (T2), repeat-not-idempotent (the served release resent is accepted as current; T2).
- Docs that move: `ARCHITECTURE.md` (T2), `docs/visibility.md` (T1).

## Review Focus

- A fenced code block holding lines that start with `#`: not a heading (T3).
- A note saved with CRLF line ends: headings are found and slices keep the bytes (T3).
- `tags` written as a block list, an inline list or one comma string: each is read (T1).
- A release naming two paths with the same bytes: both carry one approved time (T2).
- A path using a backslash, a leading slash or a dot folder: refused (T2).

## Second executor

none

## Not Built

- Loading a tokenizer: the server and publisher slices pass the counter.
- The key's creation and storage, routes, windows: later slices.

## Live check

none

## Handoffs

none

## Library contract

| question | answer | library file:line |
|---|---|---|
| Does verification refuse weak keys and non-canonical signatures | `verify_strict` does; use it, as `brain-report` does | `crates/brain-report/src/lib.rs` (`accept`) |

---

### Task 1: the `no-ai` rule

**Files:**
- Create: `crates/brain-note/src/no_ai.rs`, `crates/brain-note/tests/it/no_ai.rs`
- Modify: `crates/brain-note/src/lib.rs`, `docs/visibility.md`
- Test: `crates/brain-note/tests/it/main.rs`

**Interfaces:**
- Produces: `pub fn kept_from_ai(split: &Split<'_>) -> bool`, true when the note must reach no model.

- [ ] **Step 1: Write the failing tests**

```rust
fn kept(raw: &str) -> bool {
    brain_note::kept_from_ai(&brain_note::Split::parse(raw))
}

#[test]
fn every_spelling_of_the_tag_keeps_a_note_from_ai() {
    for raw in [
        "---\ntags: [no-ai]\n---\nx\n",
        "---\ntags:\n  - client\n  - No-AI\n---\nx\n",
        "---\ntags: client, no-ai\n---\nx\n",
        "---\ntags: client no-ai\n---\nx\n",
        "---\ntags: \"#no-ai\"\n---\nx\n",
        "text with #no-ai in it\n",
        "ends with #NO-AI.\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn doubt_about_tags_keeps_a_note_from_ai() {
    for raw in [
        "---\ntags: [a]\ntags: [b]\n---\nx\n",
        "---\ntags: |\n  no\n---\nx\n",
        "---\n  tags: [no-ai]\n---\nx\n",
        "---\nTags: [a]\n---\nx\n",
        "---\nnever closed\n",
    ] {
        assert!(kept(raw), "{raw:?}");
    }
}

#[test]
fn other_words_do_not_keep_a_note_from_ai() {
    for raw in [
        "plain\n",
        "---\ntags: [no-air, ai]\n---\nx\n",
        "we say no-ai without the mark, and #no-airline\n",
        "---\ntitle: x\n---\nbody\n",
    ] {
        assert!(!kept(raw), "{raw:?}");
    }
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo nextest run -p brain-note no_ai`
Expected: FAIL to compile, `kept_from_ai` not found.

- [ ] **Step 3: Implement `kept_from_ai` in `crates/brain-note/src/no_ai.rs`**

Withhold when `split.fm` is `Err`, when `tags` is `misplaced`, or when `get("tags")` is `Conflict` or `Other`. A `Text` or each `List` item is split at commas and whitespace, trimmed of quotes and `#`, compared ignoring ASCII case with `no-ai`. In the body, a whitespace-separated word, trimmed of punctuation other than `#` and `-`, equal to `#no-ai` ignoring case. Export it from `lib.rs`.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo nextest run -p brain-note`
Expected: PASS.

- [ ] **Step 5: Add to `docs/visibility.md`** a section "The `no-ai` tag": the spellings above, doubt withholds, and that publishing reads it; search and the other doors are unchanged by this slice.

- [ ] **Step 6: Commit**

```bash
git add crates/brain-note docs/visibility.md
git commit -m "feat: one rule for notes tagged no-ai"
```

### Task 2: the release

**Files:**
- Create: `crates/brain-release/Cargo.toml`, `crates/brain-release/src/lib.rs`, `crates/brain-release/src/release.rs`, `crates/brain-release/tests/it/main.rs`, `crates/brain-release/tests/it/release.rs`
- Modify: `Cargo.toml`, `Cargo.lock`, `crates/brain-repo-rules/tests/source.rs` (`LAYERS`, `brain-release` after `brain-index`), `ARCHITECTURE.md`

**Interfaces:**
- Produces:

```rust
pub const FORMAT: u32 = 1;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry { pub sha256: String, pub approved_at: Timestamp }
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub service: String,
    pub number: u64,
    pub previous: Option<String>,
    pub approved_at: Timestamp,
    pub notes: BTreeMap<String, Entry>,
}
/// As sent: the manifest's own bytes, its signature, and each note's text by path.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Release { pub manifest: String, pub signature: String, pub notes: BTreeMap<String, String> }
/// A release that passed `check`; only `check` makes one.
pub struct Verified { /* private */ }
impl Verified {
    pub fn manifest(&self) -> &Manifest;
    pub fn hash(&self) -> &str;        // SHA-256 hex of the manifest bytes
    pub fn fingerprint(&self) -> &str; // SHA-256 hex of the public key
    pub fn release(&self) -> &Release;
}
pub struct Last<'a> { pub manifest: &'a Manifest, pub hash: &'a str }
pub fn sign(last: Option<Last<'_>>, service: &str, notes: BTreeMap<String, String>, now: Timestamp, key: &SigningKey) -> Release;
/// The signature, format, service, paths and hashes; nothing about order.
pub fn check(release: Release, key: &VerifyingKey, service: &str) -> Result<Verified, Refused>;
pub enum Accepted { Current, Next(Verified) }
/// `check`, then the order and approved-time rules against what is served.
pub fn accept(release: Release, key: &VerifyingKey, service: &str, served: Option<&Verified>) -> Result<Accepted, Refused>;
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused { Signature, Malformed, Format, Service, Path, Notes, Order, ApprovedAt }
```

`sign` numbers one past `last` (1 with none), sets `previous` to `last.hash`, and gives each note the approved time its hash had in `last`, else `now`. A `served` whose service or fingerprint differs from the ones asked about counts as none. `check` is what a server runs on its saved release at start.

- [ ] **Step 1: Write the failing tests** in `release.rs`, with a helper `key(n: u8) -> SigningKey` from `[n; 32]`, times `t(n)` as `Timestamp::from_second(n)`:

  - `a_signed_release_is_accepted_and_a_resend_is_current`: `accept` with `served` None gives `Next`, number 1, `previous` None; the same `Release` again against it gives `Current`.
  - `one_changed_byte_anywhere_is_refused`: flip one byte of `manifest` → `Signature`; of `signature` → `Signature`; of one note's text → `Notes`.
  - `another_key_or_service_is_refused`: `check` with `key(2)` → `Signature`; with service `"other"` → `Service`.
  - `an_extra_or_missing_note_is_refused`: add to `notes`, remove from `notes` → `Notes`.
  - `a_path_leaving_the_folder_is_refused`: signed releases whose path is, in turn, each string of the Rust array `["../a.md", "/a.md", "a/../../b.md", "a\\b.md", ".git/a.md", "a//b.md", "a.txt", ""]` → `Path`.
  - `replayed_older_and_skipped_numbers_are_refused`: with release 2 served, release 1 → `Order`; a release 4 signed on top of an unaccepted 3 → `Order`; a second, different release 2 → `Order`.
  - `approved_times_follow_the_bytes`: across releases at `t(1)`, `t(2)`, ...: unchanged bytes keep `t(1)`; renamed keeps it; copied to a second path, both carry it; edited gets the new time; reverted after the edit gets the newer time; removed then returned gets the return time.
  - `a_changed_approved_time_on_unchanged_bytes_is_refused`: build the manifest by hand with the carried entry moved to `now`, sign its bytes, `accept` → `ApprovedAt`; and a new note carrying an old time → `ApprovedAt`.
  - `a_new_service_id_takes_any_number_and_keeps_the_times`: `sign` on the last release with service `"b"` yields number 2 with `t(1)` kept, and `accept` for `"b"` with `served` of `"a"` gives `Next`; the old `"a"` release against `"b"` → `Service`.
  - `a_new_key_takes_its_first_release`: served under `key(1)`, a release signed with `key(2)` and number 9 accepted under `key(2)`.
  - `another_format_or_an_unknown_field_is_refused`: hand-signed manifests with `format: 2` → `Format`; with an extra field → `Malformed`.
  - `an_empty_release_is_allowed`: no notes, accepted.

- [ ] **Step 2: Run to verify they fail**

Run: `cargo nextest run -p brain-release`
Expected: FAIL to compile (add the crate skeleton first so cargo finds it).

- [ ] **Step 3: Implement the interface.** Signature is URL-safe base64 without padding over `manifest.as_bytes()`, checked with `verify_strict` before the manifest is parsed. A path is accepted when it ends `.md`, holds no `\` or control character, and every `/`-separated part is non-empty and does not start with `.`. `Notes` unless the path sets are equal and each text hashes to its entry.

- [ ] **Step 4: Add `brain-release` to `LAYERS` and a line under Layers in `ARCHITECTURE.md`; run**

Run: `cargo nextest run -p brain-release -p brain-repo-rules`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml Cargo.lock crates/brain-release crates/brain-repo-rules ARCHITECTURE.md
git commit -m "feat: a signed release of approved notes, and the rules for accepting one"
```

### Task 3: the passage cut

**Files:**
- Create: `crates/brain-release/src/passage.rs`, `crates/brain-release/tests/it/passage.rs`
- Modify: `crates/brain-release/src/lib.rs`, `crates/brain-release/Cargo.toml` (depend on `brain-note`), `crates/brain-release/tests/it/main.rs`

**Interfaces:**
- Produces:

```rust
/// The most tokens a passage may be, its headline included.
pub const PASSAGE_TOKENS: usize = 380;
pub struct Passage<'a> { pub title: String, pub heading: String, pub text: &'a str }
impl Passage<'_> {
    /// The title it is indexed under: the title, then `: ` and the heading path when it has one.
    pub fn headline(&self) -> String;
}
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{path} line {line} has a word too long to serve")]
pub struct TooLong { pub path: String, pub line: usize }
pub fn cut<'a>(path: &str, raw: &'a str, tokens: &dyn Fn(&str) -> usize) -> Result<Vec<Passage<'a>>, TooLong>;
```

The title is `Note::parse(path, raw, Place::Kept).title`; the body is `Split::parse(raw).body`. A heading is a line of one to six `#` then a space, outside a fence opened by three backticks or tildes. `heading` is the open headings joined with ` > `, and an `#` heading equal to the title is left out of it. `text` is the section under it without its heading line, trimmed of blank lines at both ends; an empty section yields nothing. A passage fits when `tokens(headline + "\n" + text) <= PASSAGE_TOKENS`. A section that does not is split at blank lines, then line ends, then after `. `, `? ` or `! `, then whitespace, packing neighbouring pieces while they fit.

- [ ] **Step 1: Write the failing tests** with `words(s) = s.split_whitespace().count()` as the counter:

  - `every_passage_is_a_slice_of_its_note_within_the_budget`: over fixtures (frontmatter and three headings; one 1,000 word line; 600 short lines; a CRLF note; a note with a BOM; CJK sentences with spaces; a table; URLs): each `text` is found in `raw` (and its pointer lies inside `raw`), `words(headline + "\n" + text) <= 380`, none holds a frontmatter line, and every body word that is not on a heading line appears in order across the passages.
  - `headings_name_each_passage`: `# Dough\n\nintro\n\n## Sticky\n\n### At shaping\n\nflour\n` with title `Dough` gives headings `""` and `"Sticky > At shaping"`, headlines `Dough` and `Dough: Sticky > At shaping`.
  - `a_hash_line_inside_a_fence_is_not_a_heading`: a fenced block holding `# not this` stays in its section's text.
  - `crlf_headings_are_found`.
  - `a_word_too_long_stops_the_cut_and_names_the_line`: counter `s.len()`, a 500 character word on line 3 → `TooLong { path: "a.md", line: 3 }`.
  - `a_note_with_no_body_yields_nothing`.

- [ ] **Step 2: Run to verify they fail**

Run: `cargo nextest run -p brain-release passage`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `cut`.** Work in byte ranges of `raw`, so a slice is a slice by construction; one recursive splitter over an ordered list of split points, not one function per level.

- [ ] **Step 4: Run the crate and the workspace lints**

Run: `cargo nextest run -p brain-release && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo fmt --all --check`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/brain-release
git commit -m "feat: cut an approved note into passages that are exact slices of it"
```
