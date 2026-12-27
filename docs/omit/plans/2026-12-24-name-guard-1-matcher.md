# Name guard 1: the matcher crate Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Lost scratch (2026-12-24):** The review reports of this plan were restored after the scratch folder was deleted by mistake. Its task ledger is gone: the commits and the pull request are the record.

**Goal:** Move name matching into a library crate, give it the spec's folding rule, and move the room guard onto it over `names_lists` alone.

**Architecture:** A new crate, `crates/brain-names`, above `brain-platform`. It folds a text into variants that remember their source lines, and walks a trie of list entries over each. The 0.13.0 regex moves in unchanged and keeps running beside it on `names_lists`, so no post that was refused passes.

**Tech Stack:** Rust 2024, `regex`, `unicode-normalization`.

**Reuse:** `crates/brain/src/room_guard.rs` (the list expansion `lists`, the pattern `matcher`, `seen`, `SEPARATOR`, `EDGE` and their tests), `UNSEEN_CLASS` in `crates/brain/src/room.rs`, `brain_platform::fs::entries_but_files`, the fixture `crates/brain/tests/fixtures/client-names.json`.

**Spec:** `docs/omit/specs/2026-12-23-name-guard-design.md` (branch `docs/name-guard`; committed with this plan)

## Container check

The spec's `## Container check` stands: one matcher in brain.

## Global Constraints

- Every name in code, tests, fixtures, commit messages and PR text is made up. Guard: none is possible in CI (spec, "Keeping real names out of this repo"); the author runs the machine's own check over the branch before each push.
- A post 0.13.0 refused is still refused. Guard: test: `a_names_list_refuses_what_the_last_release_refused`, Task 3.
- No refusal, status line or error holds a list entry, a matched word or a folder a `*` stands for. Guard: the room guard tests in `crates/brain/tests/it/room_guard.rs`, Task 3.
- Rooms match whole words. Guard: test: `a_name_inside_a_longer_word_posts`, Task 3.
- Listed accented names match with and without the accent, for Latin, Greek and Cyrillic letters only. Guard: test: `accents_are_folded_for_latin_greek_and_cyrillic`, Task 1.
- The pull request changes under 800 lines of code, moved code included, tests and docs not counted; no waiver.

Codebase care:
- layering: `ARCHITECTURE.md`, each crate depends only on the crates below it; `brain-names` sits on `brain-platform` and nothing else of brain.
- patterns: `brain_platform::fs` for folder listing; no platform `cfg` outside `brain-platform`.
- invariants: fail closed (a list that cannot be used refuses). Prevents a silent pass. Binds: T2, T3.
- registry: `CODING_STANDARDS.md`, a config or state change is safe under the last release: no key or file changes here. Binds: T3.
- docs: `ARCHITECTURE.md`, `docs/rooms.md`.

## Review Focus

- A name written with an escape across a real line break: reported at the line where it starts (T1).
- A very long run of signs between two parts: the check finishes quickly (T1).
- A list holding only comment lines: rooms still use the 0.13.0 reading of it; `find` gives no entry (T2, T3).
- A name whose part begins or ends with a sign (`A+`, `(x) Ltd`): matched as written, never as the bare letter (T2).
- Text with a byte that is not UTF-8 beside a valid accented name: both still read (T1).

## Second executor

none

## Not Built

- `names.toml`, sources, `brain names`: the next plan.
- Everyday-word names matched only beside a second sign: the spec recommends not in this build.

## Live check

none

## Handoffs

none

## Library contract

none

---

### Task 1: The crate and the folded text

**Files:**
- Create: `crates/brain-names/Cargo.toml`, `crates/brain-names/src/lib.rs`, `crates/brain-names/src/fold.rs`
- Modify: `ARCHITECTURE.md` (one bullet after `brain-platform`)

**Interfaces:**
- Produces: `pub const UNSEEN_CLASS: &str`, `pub static UNSEEN: LazyLock<Regex>`, and in `lib.rs` the one `SEPARATOR` class that Task 2 and Task 3 use;
  `pub(crate) struct Folded { pub chars: Vec<char>, pub lines: Vec<u32> }` (one line number per char, from 1);
  `pub(crate) fn variants(text: &[u8]) -> Vec<Folded>`;
  `pub(crate) fn fold_str(s: &str) -> Vec<String>` (the same character folding, for list entries).

Rules (spec "One folding rule"):
- Bytes: valid UTF-8 stays; every other byte is read as Latin-1, byte by byte.
- Split on `\n` first; each source line keeps its number through every step, so a written `\n` adds no line number.
- Variants: as written, and with escapes written out once: `\uXXXX` (surrogate pairs joined), `\u{...}`, `\UXXXXXXXX`; `\xNN` and `\NNN` octal and `%XX` as bytes (a run of them decoded by the byte rule); `&#N;`, `&#xH;`, `&shy;`, `&zwnj;`, `&zwj;`, `&nbsp;`, `&amp;`, `&apos;`; `\n`, `\r`, `\t`, `\/`. A sequence that is not one stays as written. Text holding NUL is also given with NULs removed.
- Then `UNSEEN` removed; two forms, composed and compatibility; in each, combining marks after a Latin, Greek or Cyrillic base are dropped (decompose, drop, compose); lower case per char, with final sigma read as sigma.
- Equal variants are given once.
- `Cargo.lock` changes with the manifest.

- [ ] **Step 1: Write the failing tests** in `fold.rs`: helper `texts(&[u8]) -> Vec<String>`.

```rust
#[test] fn bytes_that_are_not_utf8_are_read_as_latin_1() // b"Zo\xebb \xc3\xa9" -> some variant == "zoeb e"
#[test] fn escapes_are_written_out_once() // for each form of "zorblat": r"Z\u006frblat", r"Z\u{6f}rblat", r"Z\U0000006Frblat", r"Z\x6frblat", r"Z\157rblat", "Z%6Frblat", "Z&#111;rblat", "Z&#x6f;rblat", "Zor&shy;blat" -> a variant == "zorblat"; r"\\u006f" gives r"\o" (decoded once)
#[test] fn the_other_escapes_are_written_out() // "&zwnj;" "&zwj;" dropped; "&nbsp;" "\\r" "\\t" a gap; "&amp;" -> "&"; "&apos;" -> "'"; "\\/" -> "/"
#[test] fn a_surrogate_pair_and_a_byte_run_join() // r"\ud835\udc33" -> "z" (compatibility form); r"\xc3\xa9" -> "e"
#[test] fn nul_bytes_are_also_removed() // b"z\0o\0r\0" -> a variant == "zor"
#[test] fn accents_are_folded_for_latin_greek_and_cyrillic() // "Zoë", "Zoe\u{308}" -> "zoe"; "\u{439}" -> "\u{438}"; Devanagari "\u{930}\u{93e}" unchanged
#[test] fn a_written_line_break_does_not_move_line_numbers() // variants(b"a\\nb\nc"): in the unescaped variant 'b' is line 1 and 'c' line 2
```

- [ ] **Step 2:** `cargo test -p brain-names`, expect FAIL to compile.
- [ ] **Step 3:** Implement. Manifest copies the form of `crates/brain-note/Cargo.toml` (workspace version, licence); dependencies `anyhow`, `brain-platform`, `regex`, `unicode-normalization`; dev `serde`, `serde_json`.
- [ ] **Step 4:** `cargo test -p brain-names -p brain-repo-rules`, expect PASS. No commit: nothing outside tests calls these yet and the pre-commit clippy denies dead code, so this task commits with Task 2.

### Task 2: Entries and the match

**Files:**
- Create: `crates/brain-names/src/list.rs`, `crates/brain-names/src/find.rs`
- Modify: `crates/brain-names/src/lib.rs`

**Interfaces:**
- Consumes: `fold::{variants, fold_str}`.
- Produces:
  `pub enum Edge { Inside, Word }`;
  `pub struct Names` with `pub fn from_list(text: &str) -> Result<Names, Unusable>`, `pub fn find(&self, text: &[u8], edge: Edge) -> Vec<u32>` (sorted, unique line numbers where a match starts), `pub fn is_in(&self, text: &[u8], edge: Edge) -> bool`;
  `pub enum Unusable { NoEntry, Nul }`.

Rules:
- List lines end at `\n`, `\r\n` or a lone `\r`. A byte order mark and leading white space go before the `#` comment test. A line of only white space, `-`, `_`, controls, `. / + ' = * ~ # | < >`, any dash (`\p{Pd}`, U+2212), backtick, box drawing (U+2500 to U+259F) and bullet marks (U+2022, U+2023, U+2043, U+25E6, U+00B7) is skipped. A NUL anywhere is `Unusable::Nul`. The skip test also runs on each folded form, and an empty one is no entry, so a line of unseen characters never matches everything.
- Parts: split where `SEPARATOR` splits today (`[\s_\p{Pd}\p{Cc}\x{2212}./+'\x{2019}]+`).
- A line with no letter or digit is one part, as written. A line whose parts are a single one-letter part but holds signs is one part, as written. Two one-letter parts need a non-empty gap.
- Gap between parts: empty, or any run of chars that are not letters, digits, marks or line breaks; a run holding a line break only when every char of it is a `SEPARATOR` char.
- `Word`: the char each side of the match is not a letter, digit or mark.
- Matching walks one trie of all entries from each start, over each variant. No regex over the list, so no size limit. A part may itself be or begin with a sign ("Zorb & Sons"), so after a part the next may start at any place in the gap run; each (node, position) is visited once per variant, which keeps a long run linear.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test] fn parts_join_by_nothing_or_any_signs() // "Acme Widgets" in "acmewidgets", "acme & | widgets", "acme_widgets", "ACME\"widgets"
#[test] fn a_name_wraps_over_lines_only_across_the_joining_signs() // "acme -\nwidgets" -> [1]; "\"acme\",\n\"widgets\"" -> []
#[test] fn inside_matches_in_a_longer_word_and_word_does_not() // "Zorb" in "azorbs": Inside [1], Word []; "Zorb" in "a zorb." both
#[test] fn initials_need_a_gap_and_one_letter_with_signs_is_as_written() // "I.T." hits "I.T", not "it"; "A+" hits "A+", not "a"
#[test] fn a_part_that_is_a_sign_joins_like_any_other() // "Zorb & Sons" hits "zorb & sons", "\"zorb\" & \"sons\""; "(x) Ltd" hits "(x) ltd", not "x ltd"; "a" + "&".repeat(100_000) returns quickly for list "Zorb & Sons" and for "& &&"
#[test] fn a_plain_listed_name_hits_accented_text() // "Zorb" hits "Z\u{f6}rb"
#[test] fn comment_and_rule_lines_are_no_entry() // "# Zorb\n---\n\u{2022}\n" -> Err(NoEntry); "\u{feff}  # x\nZorb" one entry; "a\rZorb" two
#[test] fn a_line_of_signs_matches_as_written() // "&&" hits "x && y"
#[test] fn a_nul_makes_the_list_unusable()
#[test] fn lines_are_where_a_match_starts() // "one\nZorb\n\nZorb" -> [2, 4]; escaped name across "\n" reported once
#[test] fn a_long_list_and_a_long_run_of_signs_stay_quick() // 3000 four-part names; "alpha1" + "-".repeat(100_000) + "beta1 gamma1 delta1" hits
```

- [ ] **Step 2:** `cargo test -p brain-names`, expect FAIL.
- [ ] **Step 3:** Implement `from_list` and `find`.
- [ ] **Step 4:** `cargo test -p brain-names`, expect PASS.
- [ ] **Step 5:** `git commit -m "feat(names): fold text and match list entries at two edges"` (Tasks 1 and 2)

### Task 3: The room guard on the crate

**Files:**
- Create: `crates/brain-names/src/legacy.rs`, `crates/brain-names/src/paths.rs`, `crates/brain-names/tests/fixtures/client-names.json` (moved from `crates/brain`)
- Modify: `crates/brain/src/room_guard.rs`, `crates/brain/src/room.rs:92-110`, `crates/brain/Cargo.toml`, `crates/brain-names/src/lib.rs`, `crates/brain/tests/fixtures/client-names.json` (deleted), `crates/brain/tests/it/room_guard.rs`, `docs/rooms.md`

**Interfaces:**
- Produces: `pub fn expand(pattern: &Path) -> anyhow::Result<Vec<PathBuf>>` (today's `lists`, unchanged);
  `pub struct Listed` with `pub fn from_list(text: &str) -> Result<Listed, &'static str>` and `pub fn is_in(&self, said: &Said) -> bool`: the 0.13.0 regex OR `Names` at `Edge::Word`. `pub struct Said` with `pub fn new(parts: &[&str]) -> Said` folds a post once for every list. An error from the 0.13.0 matcher (no entry by its reading, or too many names) is `Listed`'s error whatever `Names` says, as today. `Unusable` from `Names::from_list`: `NoEntry` leaves the 0.13.0 regex alone to answer; `Nul` is `Err("is missing, empty or unreadable")`.
- `brain::room` uses `brain_names::{UNSEEN, UNSEEN_CLASS}`.

`status` names a list it cannot use as the guard file writes it, never by an expanded folder.

- [ ] **Step 1: Write the failing tests.** In `legacy.rs`, carry over `the_matcher_gives_the_fixtures_answers`, `the_matcher_reads_past_what_the_eye_does`, `a_long_list_is_still_matched` against `Listed`; the fixture's unaccented miss moves to `match` (the one that flips). Add `a_names_list_refuses_what_the_last_release_refused` (a `#` line "#Zorb" and "A+" still refuse what 0.13.0 did; a list of only an en dash, an em dash, U+2212 or U+2019 is still an error). In `tests/it/room_guard.rs`: add `a_name_inside_a_longer_word_posts`, `a_name_written_as_an_escape_is_refused`; flip the status assertion to the pattern as written and assert the folder name under `*` is absent.
- [ ] **Step 2:** `cargo test -p brain-names && cargo test -p brain --test it room_guard`, expect FAIL.
- [ ] **Step 3:** Move the code; `room_guard.rs` keeps the config, `Guard`, `status`, `check`. In `docs/rooms.md`: line 29 no longer says the guard comes with the next release (0.13.0 has it), and line 38 says which signs join a name's parts, how initials and accents match, and that escapes and wrapped lines are read, as of the next release.
- [ ] **Step 4:** `scripts/test.sh`, expect PASS.
- [ ] **Step 5:** `git commit -m "feat(names): the room guard matches through brain-names"`
