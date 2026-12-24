# Name guard 3: records, `--paths`, `--batch` and `--allow` Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `records = true` and `except` in `names.toml`, and `brain names check` over many files or records with an allow file.

**Architecture:** `brain-names` turns raw record values into entries; the values come from a reader the caller passes in, since `brain-names` sits below `brain-hours`. `brain` reads the hours client directory read only for the command and for the room guard. `--allow` matches the text twice: without the allowed entry, and for that entry alone with its allowed copies blanked.

**Tech Stack:** Rust 2024, `toml`, `serde`, SQLite through `brain_index::db`.

**Reuse:** `crates/brain-names` (`Names`, `load`, `fold_str`), `brain_hours::Directory` and `Hours::directory`, `brain_index::db::open_read_only` with the made marker and migration checks of `open_made`, `crates/brain/src/names.rs` (exit codes, early dispatch), `crates/brain/tests/it/names.rs` (home helpers).

**Spec:** `docs/omit/specs/2026-12-23-name-guard-design.md` ("Sources" and "What a guard calls")

## Container check

The spec's `## Container check` stands: one matcher in brain.

## Global Constraints

- Every name in code, tests, fixtures, commit messages and PR text is made up. Guard: none is possible in CI (spec, "Keeping real names out of this repo"); the author runs the machine's own check over the branch before each push.
- Nothing on stdout, stderr or in `brain status` holds an entry, an expanded folder or a matching path. Guard: test: `no_output_names_an_entry_or_a_folder`, existing, extended in T3 and T4 to records, `--paths`, `--batch` and `--allow`.
- A guard lets text through only on exit 0 with `clean`, so every failure to check exits 3. Guard: test: `an_input_that_cannot_be_checked_exits_3`, T3.
- Under 800 lines of code against `feat/name-guard-sources`, tests and docs not counted; no waiver. Guard: the last step counts them.

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-names` sits on `brain-platform` alone and names no record store.
- patterns: exit codes and `guarded` of `crates/brain/src/names.rs`; databases open through `crates/brain-index/src/db.rs` alone; no platform `cfg` outside `brain-platform`.
- invariants: fail closed (a source or input that cannot be read is an error, never skipped). Prevents a silent pass. Binds: T1, T2, T3, T4.
- registry: `CODING_STANDARDS.md`, a config change is safe under the last release: `records` and `except` are unknown keys to the release before this one, which refuses them (exit 3, guarded rooms refuse). Binds: T2.
- docs: `crates/brain-names/CONTEXT.md`, `docs/rooms.md`, the spec.

## Review Focus

- A machine with hours never turned on and `records = true`: exit 3 naming the source, never a pass (T2).
- `except` naming a word that is also a line of a list file: the list line still refuses (T1).
- An allowed name that is part of a longer listed name in the same text: the longer one still named (T4).
- A path that is a directory among good files: the whole call exits 3 with no `checked` line (T3).
- A `--batch` input cut off inside a record: exit 3, not a short `checked` count (T3).

## Second executor

none

## Not Built

- The memory file, the window, `brain names status` and `accept`: the fourth pull request.
- Client marks on person and company notes: after the people and CRM work.
- An allow copy in another spelling than the allow file writes is not cleared: it only adds refusals.

## Live check

- [after merge: the maintainer] `records = true` against the real client directory with the daemon stopped.
- [after merge: the maintainer] A guard script runs `--paths` over a staged commit.

## Handoffs

none

## Library contract

| question | answer | where |
|---|---|---|
| Can a closed WAL database be opened read only in a folder that cannot be written | only when `-wal` and `-shm` are there; SQLite deletes them at the last close unless told to keep them | sqlite.org/wal.html, "Read-Only Databases"; probed in T2 step 1 |

---

### Task 1: Entries from records, and `except`

**Files:**
- Create: `crates/brain-names/src/records.rs`
- Modify: `crates/brain-names/src/lib.rs`, `crates/brain-names/src/list.rs`, `crates/brain-names/src/sources.rs`
- Test: `records.rs` (unit), `crates/brain-names/tests/it/sources.rs`

**Interfaces:**
- Produces: `pub struct Record { pub name: String, pub domains: Vec<String>, pub contacts: Vec<String>, pub projects: Vec<String> }`
- Produces: `pub type Records<'a> = &'a dyn Fn() -> Result<Vec<Record>, &'static str>;` and `Wanted.records: Records<'a>`
- Produces: `pub(crate) fn entries(records: &[Record]) -> Vec<String>` and `pub(crate) fn key(entry: &str) -> Vec<Vec<String>>` (the parts of each folded form, accents kept, so two entries are the same when a form's parts are equal after folding case, composition and compatibility form).
- `names.toml`: `[[source]] records = true` alone in its table; top level `except = [..]`. `records = false`, or `records` with another key, is the config error of a mixed source. `shown` is `records = true`.

Rules (spec "Sources"): name with and without a trailing legal word from the closed list `ltd`, `limited`, `inc`, `incorporated`, `llc`, `llp`, `lp`, `plc`, `gmbh`, `ag`, `bv`, `nv`, `pty`, `co`, `company`, `corp`, `corporation`, `trust` (dots ignored; the shorter form only with three or more letters or digits); each domain; a contact holding `@` is an address (with `Name <address>`, both), the address whole and its domain unless the domain is free mail (`gmail.com`, `googlemail.com`, `outlook.com`, `hotmail.com`, `live.com`, `msn.com`, `yahoo.com`, `icloud.com`, `me.com`, `mac.com`, `proton.me`, `protonmail.com`, `aol.com`, `gmx.com`, `xtra.co.nz`); a contact with a letter and no digit and no `@` is a name; any other contact is ignored; each project name; active and past clients alike.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_record_gives_its_entries() {
    let r = Record {
        name: "Zorblat Widgets Ltd".into(),
        domains: vec!["zorblat.example".into()],
        contacts: vec![
            "Quill Vantor <quill@vantor.example>".into(),
            "mo@gmail.com".into(),
            "Ysolde".into(),
            "021 555 0100".into(),
        ],
        projects: vec!["Bluefin".into()],
    };
    assert_eq!(entries(&[r]), [
        "Zorblat Widgets Ltd", "Zorblat Widgets", "zorblat.example", "Quill Vantor",
        "quill@vantor.example", "vantor.example", "mo@gmail.com", "Ysolde", "Bluefin",
    ]);
}

#[test]
fn a_short_remainder_is_not_a_name() {
    let r = Record { name: "Qx Ltd".into(), domains: vec![], contacts: vec![], projects: vec![] };
    assert_eq!(entries(&[r]), ["Qx Ltd"]);
}
```

In `tests/it/sources.rs`: `except_clears_a_record_entry_and_no_list_line` (records give `Ysolde` and `Bluefin`, a `files` source gives `Bluefin`, `except = ["ysolde", "BLUEFIN"]`: `Ysolde` is not found, `Bluefin` is); `records_left_with_no_entry_are_an_empty_source` (one record excepted whole, and no record at all: one failure each); `records_that_cannot_be_read_say_why` (reader returns `Err("x")`: failure `records = true x`).

- [ ] **Step 2:** `scripts/test.sh -p brain-names` fails to compile.
- [ ] **Step 3:** Implement. `except` filters `entries` output by `key` before `Names::add_list` of the joined lines; a record value holding a line break is split by `add_list` as a list line would be, and a NUL is the `NUL` error. Entries are not list lines: one starting `#` must still be added, so add each entry through a new `pub(crate) fn add_entry(&mut self, entry: &str) -> bool` in `list.rs`, which `add_list` also calls after its comment test.
- [ ] **Step 4:** tests pass. **Step 5:** Commit `feat(names): records and except as a source`.

### Task 2: brain reads the client directory read only

**Files:**
- Modify: `crates/brain-index/src/db.rs`, `crates/brain-hours/src/store.rs`, `crates/brain/src/names.rs`, `crates/brain/src/room_guard.rs`
- Test: `crates/brain-index/src/db.rs` or its `tests/it`, `crates/brain/tests/it/names.rs`, `crates/brain/tests/it/room_guard.rs`

**Interfaces:**
- Consumes: `brain_names::{Record, Records}`, `Wanted.records`.
- Produces: `db::open_made_read_only(data: &Path, file: &str, migrations: &Migrations, busy: Duration) -> anyhow::Result<Connection>`: no made marker, missing file or behind is `store::Updating`; newer is `store::Newer`; opened `SQLITE_OPEN_READ_ONLY`.
- Produces: `brain_hours::read_directory(data: &Path) -> anyhow::Result<Directory>`, busy 1 s.
- Produces: `brain` `pub fn records(data: &Path) -> Result<Vec<Record>, &'static str>` with the words `needs the brain daemon started once` (Updating), `needs a newer brain: update it` (Newer), `cannot read the client records` (other).

- [ ] **Step 1: Probe and failing test.** `a_check_reads_records_with_no_daemon_and_a_read_only_data_folder` in `tests/it/names.rs`: add a client through `Hours` on a made store, drop every connection, set the data folder and its files read only, run `names check` with `records = true` and stdin `Zorblat Widgets`, expect exit 1 and stdout `1`. Run it. It tells whether SQLite removed `-wal` and `-shm`. Unix permissions are set through `brain_platform`'s existing test helpers; if none sets a folder read only, add one there.
- [ ] **Step 2:** Implement the reader. If step 1 fails on the missing `-wal`, keep the files in place in the one writable opener of `db.rs` with `SQLITE_FCNTL_PERSIST_WAL` through `rusqlite::ffi`, beside the existing `unsafe` there, and pin it with `a_closed_writer_leaves_the_wal_files` (both files exist after the last close). If `file_control` cannot be used, stop and ask.
- [ ] **Step 3:** Failing tests `records_that_were_never_made_exit_3` (no store: exit 3, stderr holds `records = true` and `daemon`), `a_store_from_a_newer_brain_exits_3`, and in `room_guard.rs` `a_record_name_refuses_a_guarded_post`.
- [ ] **Step 4:** Pass the reader in `names.rs` and `Rules::sources`; `--only-lists` never calls it.
- [ ] **Step 5:** Commit `feat(names): read the client records read only`.

### Task 3: `--paths` and `--batch`

**Files:**
- Create: `crates/brain/src/names_inputs.rs`
- Modify: `crates/brain/src/names.rs`, `crates/brain/src/main.rs` (module), `crates/brain-platform/src/fs.rs` (a path from bytes, only if none exists)
- Test: `crates/brain/tests/it/names.rs`

**Interfaces:**
- Produces: `pub struct Input { pub label: Vec<u8>, pub content: Vec<u8> }`, `pub fn from_paths(stdin: &[u8]) -> Result<Vec<Input>, &'static str>`, `pub fn from_batch(stdin: &[u8]) -> Result<Vec<Input>, &'static str>`.

Rules (spec "What a guard calls"): `--paths` reads NUL separated paths, one trailing NUL is no extra path, an empty path between NULs, a directory, a pipe or an unreadable file is an error; only a regular file is read, checked on the opened file so a pipe never blocks. A `--batch` record is `<label bytes> <content bytes>\n`, label, content; a bad header or a cut record is an error. Empty stdin is `checked 0`. Label and content are matched the same way. Output is `<index> clean|named` per input from 0, then `checked <N>`, written only after every input is checked. Exit 1 if any is named. `--paths` with `--batch` is exit 2.

- [ ] **Step 1: Failing tests** with the file's own run helper: `paths_name_each_file_by_content_and_by_path` (three files: clean, name inside, name in the file name; stdout `0 clean\n1 named\n2 named\nchecked 3\n`, exit 1); `batch_names_each_record` (stdout for two records, exit 0 when both clean); `an_input_that_cannot_be_checked_exits_3` (directory among files; missing file; batch header `5\n`; content shorter than declared; each exit 3 and stdout empty); `empty_input_is_checked_0`; `paths_and_batch_together_are_wrong_usage`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass. **Step 5:** Commit `feat(names): check many files or records in one call`.

### Task 4: `--allow`, and the docs

**Files:**
- Create: `crates/brain-names/src/allow.rs`
- Modify: `crates/brain-names/src/sources.rs` (a source keeps its entries), `crates/brain-names/src/lib.rs`, `crates/brain/src/names.rs`, `docs/rooms.md`, `crates/brain-names/CONTEXT.md`, the spec (status line, and the legal word and free mail lists named as in code)
- Test: `allow.rs` (unit), `crates/brain/tests/it/names.rs`

**Interfaces:**
- Produces: `pub struct Allow` with `Allow::parse(text: &str) -> Result<Allow, &'static str>`; `pub fn named(sources: &[Source], allow: &Allow, label: &[u8], content: &[u8], edge: Edge) -> bool`.
- A source keeps its entry lines beside its matcher, so a matcher without a label's allowed entries can be built, once per label the allow file names.

Rules (spec): lines are `label<TAB>name[<TAB>exact line]`; a line starting `#` and a blank line are skipped; any other shape, or a file that cannot be read, is exit 3. `label` equals the passed label bytes. The label itself is matched against every entry: an allow never clears a path or label. In the content, a copy is the name exactly as the allow line writes it, with no letter, digit, `.`, `-` or `_` touching it, and with a third column only on a line that equals it after trimming. Matching: every entry but the allowed ones over the unchanged content, then the allowed ones alone over the content with each copy replaced by U+FFFD. `--allow` without `--paths` or `--batch` is exit 2.

- [ ] **Step 1: Failing tests:** `an_allow_line_clears_its_own_entry_alone` (entries `Zorb` and `Zorb Holdings`, allow `Zorb` for `a.txt`: content `Zorb` clean, `Zorb Holdings` named, `Zorb.example` named, `Zorb` under label `b.txt` named); `a_third_column_clears_that_line_alone` (two lines holding the name, one allowed: named; only the allowed one: clean); `a_path_is_never_cleared`; `an_allow_file_that_cannot_be_read_exits_3`; `allow_without_inputs_is_wrong_usage`; extend `no_output_names_an_entry_or_a_folder`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass, then `scripts/test.sh -p brain-names -p brain-repo-rules` and `scripts/test.sh -p brain -E 'test(/^(names|room_guard|room|cli)::/)'`, clippy `-D warnings` on the four crates, count code lines.
- [ ] **Step 5:** Commit `feat(names): allow one name for one input`, then push and open a draft PR against `feat/name-guard-sources`.
