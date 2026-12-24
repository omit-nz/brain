# Name guard 3: records, `--paths`, `--batch` and `--allow` Implementation Plan

> **For agentic workers:** Execute this plan task by task with the skill chosen at handoff. Steps use checkbox (`- [ ]`) syntax for tracking.

**Lost scratch (2026-12-24):** The scratch folder was deleted by mistake during Task 2. The plan review was restored and the task ledger rebuilt: its lines for Tasks 1 and 2 are a summary, not the originals.

**Goal:** `records = true` and `except` in `names.toml`, and `brain names check` over many files or records with an allow file.

**Architecture:** `brain-names` turns raw record values into entries; the values come from a reader the caller passes in, since `brain-names` sits below `brain-hours`. `brain` reads the hours client directory read only for the command and for the room guard. `--allow` matches the text twice: without the allowed entry, and for that entry alone with its allowed copies blanked.

**Tech Stack:** Rust 2024, `toml`, `serde`, SQLite through `brain_index::db`.

**Reuse:** `crates/brain-names` (`Names`, `load`, `fold`), `brain_hours::Directory` and `Hours::directory`, the made marker and migration checks of `brain_index::db::open_made` (not its path through `current_there`, which changes file modes), `crates/brain/src/names.rs` (exit codes, early dispatch), `crates/brain/tests/it/names.rs` (home helpers).

**Spec:** `docs/omit/specs/2026-12-23-name-guard-design.md` ("Sources" and "What a guard calls")

## Container check

The spec's `## Container check` stands: one matcher in brain.

## Global Constraints

- Every name in code, tests, fixtures, commit messages and PR text is made up. Guard: none is possible in CI (spec, "Keeping real names out of this repo"); the author runs the machine's own check over the branch before each push.
- "Nothing on stdout, stderr or in `status` holds an entry, an expanded folder or a matching path." (spec, "What a guard calls"). Guard: test: `no_output_names_an_entry_or_a_folder`, existing, extended in T2 to a records client and `brain status`, in T3 to `--paths` and `--batch`, in T4 to `--allow`.
- A guard lets text through only on exit 0 with `clean`, or for many inputs only those printed `clean` when the exit is 0 or 1 and `checked <N>` matches; every failure to check exits 3. Guard: test: `records_that_were_never_made_exit_3`, test: `a_store_from_a_newer_brain_exits_3`, test: `an_input_that_cannot_be_checked_exits_3`, test: `an_allow_file_that_cannot_be_read_exits_3`.
- Under 800 lines of code against `feat/name-guard-sources`, tests and docs not counted; no waiver. Guard: the last step counts them.

Codebase care:
- layering: `ARCHITECTURE.md`; `brain-names` sits on `brain-platform` alone and names no record store.
- patterns: exit codes and `guarded` of `crates/brain/src/names.rs`; databases open through `crates/brain-index/src/db.rs` alone; no platform `cfg` outside `brain-platform`.
- invariants: fail closed (a source or input that cannot be read is an error, never skipped). Prevents a silent pass. Binds: T1, T2, T3, T4.
- registry: `CODING_STANDARDS.md`, a config change is safe under the last release: `records` and `except` sit in `names.toml`, which no release reads (a new name); a 0.13.x process keeps to `names_lists`, so records do not guard its posts. Binds: T2.
- size: `brain-index/src/db.rs` and `brain-platform/src/fs.rs` are long already, so what T2 and T3 add to them goes in child modules (as `db/keyed.rs` is). Binds: T2, T3.
- hooks: the pre-commit runs clippy over the workspace, so every task's commit compiles the workspace. Binds: T1 to T4.
- docs: `crates/brain-names/CONTEXT.md`, `docs/rooms.md`, `processes/databases.md`, the spec.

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

## Live check

- [after merge: the maintainer] `records = true` against the real client directory with the daemon stopped.
- [after merge: the maintainer] A guard script runs `--paths` over a staged commit.

## Handoffs

none

## Library contract

| question | answer | where |
|---|---|---|
| Can a closed WAL database be opened read only in a folder that cannot be written | only when `-wal` and `-shm` are there | sqlite.org/wal.html, "Read-Only Databases"; probed in T2 step 1 |
| Which connection's `PERSIST_WAL` counts | the closing one; without it the log is deleted | bundled `sqlite3.c:69492-69500` (libsqlite3-sys 0.39.1) |
| Is a kept log emptied | only when `journal_size_limit` is not negative | bundled `sqlite3.c:69501-69508` |

---

### Task 1: Entries from records, and `except`

**Files:**
- Create: `crates/brain-names/src/records.rs`
- Modify: `crates/brain-names/src/lib.rs`, `crates/brain-names/src/list.rs`, `crates/brain-names/src/fold.rs`, `crates/brain-names/src/sources.rs`, `crates/brain/src/names.rs`, `crates/brain/src/room_guard.rs` (each passes `records: &|| Err("cannot read the client records")` until T2, so it fails closed)
- Test: `records.rs` (unit), `crates/brain-names/tests/it/sources.rs`

**Interfaces:**
- Produces: `pub struct Record { pub name: String, pub domains: Vec<String>, pub contacts: Vec<String>, pub projects: Vec<String> }`
- Produces: `pub type Records<'a> = &'a dyn Fn() -> Result<Vec<Record>, &'static str>;` and `Wanted.records: Records<'a>`
- Produces: `pub(crate) fn entries(records: &[Record]) -> Vec<String>` and `pub(crate) fn key(entry: &str) -> Vec<Vec<String>>`: the parts of each folded form with accents kept (a parameter on `fold`, no copy of it). Two entries are the same name only when all forms are equal.
- `names.toml`: `[[source]] records = true` alone in its table; top level `except = [..]`. `records = false`, or `records` with another key, is the config error of a mixed source. `shown` is `records = true`.

Rules (spec "Sources"): name with and without a trailing legal word from the closed list `ltd`, `limited`, `inc`, `incorporated`, `llc`, `llp`, `lp`, `plc`, `gmbh`, `ag`, `bv`, `nv`, `pty`, `co`, `company`, `corp`, `corporation`, `trust` (dots ignored; stripped repeatedly, trimming a trailing `,`, `&` and spaces after each, so `Zorblat Widgets Pty Ltd` and `Zorblat Widgets, Inc.` give `Zorblat Widgets`; a shorter form only with three or more letters or digits); each domain; a contact holding `@` is an address (with `Name <address>`, both), the address whole and its domain unless the domain is free mail (`gmail.com`, `googlemail.com`, `outlook.com`, `hotmail.com`, `live.com`, `msn.com`, `yahoo.com`, `icloud.com`, `me.com`, `mac.com`, `proton.me`, `protonmail.com`, `aol.com`, `gmx.com`, `xtra.co.nz`); a contact with a letter and no digit and no `@` is a name; any other contact is ignored; each project name; active and past clients alike.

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

In `tests/it/sources.rs`: `except_clears_a_record_entry_and_no_list_line` (records give `Ysolde` and `Bluefin`, a `files` source gives `Bluefin`, `except = ["ysolde", "BLUEFIN"]`: `Ysolde` is not found, `Bluefin` is); `records_left_with_no_entry_are_an_empty_source` (one record excepted whole, and no record at all: one failure each); `records_that_cannot_be_read_say_why` (reader returns `Err("x")`: failure `records = true x`). Add `a_record_project_starting_with_a_hash_is_found` (`#zorb-launch`), and `Zorblat Widgets Pty Ltd` and `Zorblat & Co` cases to `a_record_gives_its_entries`. The existing test that asserts `records = true` and `except` are config errors changes to the new shapes, and the config error text names all three table shapes.

- [ ] **Step 2:** `scripts/test.sh -p brain-names` fails to compile.
- [ ] **Step 3:** Implement. `except` filters `entries` output by `key`. Records never go through `add_list`: for each entry a NUL is the `NUL` error, then it is split at the breaks `add_list` splits at and each piece goes to a new `pub(crate) fn add_entry(&mut self, entry: &str) -> bool` in `list.rs`, which `add_list` also calls after its comment test. So an entry starting `#` is kept. T4's rebuilt matchers use the same function for record entries.
- [ ] **Step 4:** tests pass, and `cargo clippy --workspace --all-targets -- -D warnings`. **Step 5:** Commit `feat(names): records and except as a source`.

### Task 2: brain reads the client directory read only

**Files:**
- Create: `crates/brain-index/src/db/made_read_only.rs` (the read only opener and the WAL helper)
- Modify: `crates/brain-index/src/db.rs`, `crates/brain-hours/src/store.rs`, `crates/brain-hours/src/lib.rs`, `crates/brain/src/names.rs`, `crates/brain/src/room_guard.rs`, `crates/brain/src/config.rs`, `processes/databases.md`
- Test: `crates/brain-index/src/db.rs` or its `tests/it`, `crates/brain/tests/it/names.rs`, `crates/brain/tests/it/room_guard.rs`

**Interfaces:**
- Consumes: `brain_names::{Record, Records}`, `Wanted.records`.
- Produces: `db::open_made_read_only(data: &Path, file: &str, migrations: &Migrations, busy: Duration) -> anyhow::Result<Connection>`: no made marker, missing file or behind is `store::Updating`; newer is `db::Newer`; opened `SQLITE_OPEN_READ_ONLY`; it reads metadata only and never calls `current_there` or `tighten_private_file`.
- Produces: `Guard::load(config_dir: &Path, data_dir: &Path)`.
- Produces: `brain_hours::read_directory(data: &Path) -> anyhow::Result<Directory>`, busy 1 s.
- Produces: `brain` `pub fn records(data: &Path) -> Result<Vec<Record>, &'static str>` with the words `needs the brain daemon started once` (Updating), `needs a newer brain: update it` (Newer), `cannot read the client records` (other).

- [ ] **Step 1: Failing tests.** `a_check_reads_records_with_no_daemon_and_a_read_only_data_folder` in `tests/it/names.rs`: add a client through `Hours` on a made store, drop every connection, set the data folder and its files read only, run `names check` with `records = true` and stdin `Zorblat Widgets`, expect exit 1, stdout `1`, and every file mode as it was. `every_writable_opener_keeps_the_wal_empty` in `brain-index`: close last through `open`, `open_existing`, `open_made` and `attach` in turn; after each, `-wal` and `-shm` exist and `-wal` is 0 bytes. Permissions go through `brain_platform`'s test helpers, adding one if none sets a folder read only; on Windows assert only that the check answers (a read only folder still takes new files there).
- [ ] **Step 2:** Implement. SQLite deletes `-wal` and `-shm` at the last close unless the closing connection was told to keep them, so one helper sets `SQLITE_FCNTL_PERSIST_WAL` (through `rusqlite::ffi`, beside the existing `unsafe`) and `PRAGMA journal_size_limit = 0` (or a kept log holds removed client names), and every writable opener of `db.rs` calls it: `connect`, `open_never_making`, `open_current`, `attach` (with the schema name), `quick_check` and `open_copy`. Tests that expect no `-wal` after a close (`copies`, store, fold and upgrade tests) are read and updated where the new rule changes them; `shrink` keeps working. If `file_control` cannot be used, stop and ask.
- [ ] **Step 3:** Failing tests `records_that_were_never_made_exit_3` (no store: exit 3, stderr holds `records = true` and `daemon`; and a made, empty store: exit 3), `a_store_from_a_newer_brain_exits_3`, and in `room_guard.rs` `a_record_name_refuses_a_guarded_post`. The existing `every_source_that_cannot_be_used_exits_3` expects the records wording.
- [ ] **Step 4:** Pass the reader in `names.rs` and `Rules::sources` (`Rules` holds the data folder; `config.rs` passes it); `--only-lists` never calls it. Run `scripts/test.sh -p brain-index -p brain-hours -p brain-platform` and the `brain` names and rooms tests.
- [ ] **Step 5:** Commit `feat(names): read the client records read only`.

### Task 3: `--paths` and `--batch`

**Files:**
- Create: `crates/brain/src/names_inputs.rs`, `crates/brain-platform/src/input.rs`
- Modify: `crates/brain/src/names.rs`, `crates/brain/src/main.rs` (module), `crates/brain-platform/src/lib.rs`
- Test: `crates/brain/tests/it/names.rs`

**Interfaces:**
- Produces: `pub struct Input { pub label: Vec<u8>, pub content: Vec<u8> }`, `pub fn from_paths(stdin: &[u8]) -> Result<Vec<Input>, &'static str>`, `pub fn from_batch(stdin: &[u8]) -> Result<Vec<Input>, &'static str>`; in `brain_platform::input`, `pub fn path(bytes: &[u8]) -> Option<PathBuf>` and `pub fn read_regular(path: &Path) -> io::Result<Vec<u8>>`, which opens without following a link and without blocking on a pipe (`O_NOFOLLOW`, `O_NONBLOCK` on Unix; a reparse point is refused on Windows) and reads only a regular file, checked on the opened handle.

Rules (spec "What a guard calls"): `--paths` reads NUL separated paths, one trailing NUL is no extra path, an empty path between NULs, a directory, a pipe, a link (its target is what a commit would publish, and reading through it checks something else) or an unreadable file is an error. A `--batch` record is `<label bytes> <content bytes>\n`, label, content; a bad header or a cut record is an error. Empty stdin is `checked 0`. Label and content are matched the same way. Output is `<index> clean|named` per input from 0, then `checked <N>`, written only after every input is checked. Exit 1 if any is named. `--paths` with `--batch` is exit 2.

- [ ] **Step 1: Failing tests** with the file's own run helper: `paths_name_each_file_by_content_and_by_path` (three files: clean, name inside, name in the file name; stdout `0 clean\n1 named\n2 named\nchecked 3\n`, exit 1); `batch_names_each_record` (stdout for two records, exit 0 when both clean); `an_input_that_cannot_be_checked_exits_3` (directory among files; missing file; batch header `5\n`; content shorter than declared; each exit 3 and stdout empty); `empty_input_is_checked_0`; `paths_and_batch_together_are_wrong_usage`; on Unix, in `brain-platform`, `a_pipe_and_a_link_are_refused_at_once`. The existing `usage_is_exit_2` cases that expect `--paths` and `--batch` to be exit 2 are removed. Extend `no_output_names_an_entry_or_a_folder`. T4 adds to the spec that a link is exit 3.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass. **Step 5:** Commit `feat(names): check many files or records in one call`.

### Task 4: `--allow`, and the docs

**Files:**
- Create: `crates/brain-names/src/allow.rs`
- Modify: `crates/brain-names/src/sources.rs` (a source keeps its entries), `crates/brain-names/src/lib.rs`, `crates/brain/src/names.rs`, `docs/rooms.md`, `crates/brain-names/CONTEXT.md`, the spec (status line, the legal word and free mail lists named as in code, the exact-spelling rule for an allow copy, a link in `--paths` as exit 3)
- Test: `allow.rs` (unit), `crates/brain/tests/it/names.rs`

**Interfaces:**
- Produces: `pub struct Allow` with `Allow::parse(text: &str) -> Result<Allow, &'static str>`; `pub fn named(sources: &[Source], allow: &Allow, label: &[u8], content: &[u8], edge: Edge) -> Result<bool, &'static str>`, an `Err` for any source that cannot be used.
- A source keeps its entry lines beside its matcher, so a matcher without a label's allowed entries can be built, once per label the allow file names.

Rules (spec): lines are `label<TAB>name[<TAB>exact line]`; a line starting `#` and a blank line are skipped; any other shape, or a file that cannot be read, is exit 3. `label` equals the passed label bytes. The label itself is matched against every entry: an allow never clears a path or label. In the content, a copy is the name exactly as the allow line writes it, and with a third column only on a line that equals it after trimming. It is no copy when, skipping characters that do not show, either side touches a letter, digit, mark, any dash (`\p{Pd}` and U+2212), `.`, `_`, `\`, `&` or `%`. Matching: every entry whose key no allow line for this label names, over the unchanged content; then, for each allowed name by itself, the entries with its key over a copy of the content in which only that name's copies are replaced by U+FFFD. Named if any pass names. One name's blanked copies are never seen by another name's pass. `--allow` without `--paths` or `--batch` is exit 2.

- [ ] **Step 1: Failing tests:** `an_allow_line_clears_its_own_entry_alone` (entries `Zorb` and `Zorb Holdings`, allow `Zorb` for `a.txt`: content `Zorb` clean, `Zorb Holdings` named, `Zorb.example` named, `Zorb` under label `b.txt` named); `a_third_column_clears_that_line_alone` (two lines holding the name, one allowed: named; only the allowed one: clean); `a_path_is_never_cleared`; `an_allow_file_that_cannot_be_read_exits_3`; `two_allowed_names_do_not_clear_each_other` (allow `Zorb`, and `Zorb Holdings` with third column `Zorb Holdings is the supplier`: content `the Zorb Holdings invoice` is named; both allowed whole file: `Zorb HOLDINGS`, and `Zorb` then `Holdings` on the next line, are named); `a_copy_inside_a_longer_token_is_not_cleared` (`Zorb\u{200b}s`, `Zorb&#46;example`, `Zorb%2Eexample`, `Zorb\u{2013}x`); a broken source with `--allow` exits 3; `allow_without_inputs_is_wrong_usage`; extend `no_output_names_an_entry_or_a_folder`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass, then `scripts/test.sh -p brain-names -p brain-repo-rules` and `scripts/test.sh -p brain -E 'test(/^(names|room_guard|room|cli)::/)'`, clippy `-D warnings` on the four crates, count code lines.
- [ ] **Step 5:** Commit `feat(names): allow one name for one input`, then push and open a draft PR against `feat/name-guard-sources`.
