# Screen context 1: capture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain records what is on screen as encrypted segments on macOS, Windows and Linux (X11), shows it in a tray, and ships on macOS as a signed `Brain.app`.

**Architecture:** `brain-screen` (new crate, in `LAYERS` between `brain-hours` and `brain-release`) holds the store, stretches, gates and marks as plain Rust tested with the port's fake probe. Probes, dialog, login start, the tray and the shortcut live in `brain-platform`, the last two behind a `gui` feature only `brain-tray` enables. `brain-tray` (new binary crate, in `LAYERS` beside `brain`) holds `tray.lock` and acts only through `brain screen` commands.

**Tech Stack:** Rust 2024; rusqlite `bundled-sqlcipher-vendored-openssl` with `functions`; `keyring-core` with the three store crates (the sync plan's Task 9); `objc2` 0.6 family (macOS); `windows` (Windows, UI Automation); `x11rb`, `atspi` (Linux); `tray-icon`, `global-hotkey` (feature `gui`).

**Spec:** `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`. Written against `origin/main` at `d7186f09`; cites are symbols, with lines only where a symbol is ambiguous.

## Container check

The spec's stands. No new cache; the one new store is the keyed screen file (`files::SCREEN`); the one new process is `brain-tray`.

## Global Constraints

- Part 1 has no code that reads window text or pixels: the `Probe` trait carries no `window_text` or `ocr_window` (the port's are not ported) and `brain-screen` has no text scrub. Guard: the compiler; test: `the_probe_has_no_text_or_pixel_method` (T6a, a source scan of `probe.rs` for those names with a planted copy that must fail).
- A gated window is never read past the call that gated it. Guard: test: `a_gated_window_is_never_read` (T6a), asserting on `FakeProbe.calls`, never on a panic: the port's `tick` catches panics into `Tick::Failed`.
- No title, address or app name of a sample reaches any door but `brain screen state`, nor any file in plain text. Guard: test: `screen_metadata_never_leaves` (T5b).
- Capture only while `brain-tray` holds its lock. Guard: test: `no_tray_no_capture` (T6b).
- Platform code in one crate. Guard: test: `platform_code_lives_in_one_crate` (existing, `source.rs`).
- `brain` links no GUI library. Guard: test: `brain_links_no_gui_crate` (T10a): runs `cargo tree --locked -p brain -e normal,features` (the form `ci.yml` already uses) and fails on `brain-platform feature "gui"`, `tray-icon`, `global-hotkey`, `gtk`, `muda`; a planted output naming each must fail.
- One opener. Guard: test: `one_connection_opener` (existing; `db.rs` alone calls `Connection::open`).
- One door to the screen store: only `crates/brain-screen/src/store.rs` opens `files::SCREEN`. Guard: test: `screen_store_has_one_door` (T5a).
- A test stub for an OS tool is read only in debug builds, and every test isolates it. Guard: test: `confined_isolates_external_binaries` (existing), extended in T2a for `BRAIN_SCHTASKS`, `BRAIN_SYSTEMCTL`, `BRAIN_XDG_AUTOSTART`; test: `new_tool_stubs_are_debug_only` (T2a, a source scan: each new name is read under `cfg(debug_assertions)` only). `BRAIN_LAUNCHCTL`, read in release today, stays as it is.
- Every PR at most 800 lines of source and config (tests and fixtures not counted); no file grows past 500 lines, and a file already past it gets new code in a new module. Each PR's last step runs `git diff --numstat origin/main...` and puts the sums in the PR body.
- Made-up fixtures only. Guard: the push's public words check.

**Codebase care**
- Layering: `ARCHITECTURE.md` "Layers"; `LAYERS` in `crates/brain-repo-rules/tests/source.rs`; an unlisted crate fails `layers()`.
- Patterns: the opener `db::open(path, &Migrations, Durability)`; a store file named once in `crates/brain-index/src/files.rs`; migrations in `crates/<crate>/migrations/<namespace>/` declared as `Migrations` (`every_migration_file_is_a_declared_step`); daemon jobs by interval and `Instant` (`daemon.rs`); `brain_platform::fs::Lock` (`try_acquire`, `is_held`; `is_held` is false when the file is missing, so the tray creates it).
- Invariants:
  - Fail closed on an unreadable directory, never list, catalogue, key, tray, bus or display. Binds: T3, T6a, T6b, T7a, T8, T9.
  - A delete or pause holds inside the write transaction. Binds: T5b, T6b.
  - Only the daemon writes a stretch or a segment; commands write requests (marks, pauses, forgets) the daemon folds in. Binds: T6b, T6c.
  - Every path brain writes for its own binary goes through `update::program(bin)`. Binds: T1a.
- Registry: R9 (every way in has a way out) binds T6c, T10a; R11 binds T7a, T8, T9; R13 (no derived copy a delete misses) binds T4, T5b; R14 (no dead code) binds T5a, T6a.
- Docs: `ARCHITECTURE.md` (crates, `brain-tray`, Platforms), `docs/release.md`, `docs/limits.md` (each bullet with its pinning test), the README's privacy section and planned lines, `NOTICE`.

## Review Focus

1. The tray dies mid-stretch: the open segment closes at the last sample. Pinned: test: `a_dead_tray_closes_the_open_segment` (T6b).
2. Two trays: the second exits. Pinned: test: `a_second_tray_exits` (T10a).
3. The key is refused after an update: capture stays off and `brain status` says why. Pinned: test: `an_unreadable_key_keeps_capture_off` (T6b).
4. A window that changes while it is read. Pinned: test: `a_window_changed_mid_read_drops_the_sample` (T6a).
5. Turning `service::SUPPORTED` and `dialog::can_ask()` on for Windows and Linux: every reader changes behaviour. Pinned: one test per reader (T2a, T2b).
6. The install moves into the bundle while doors and hooks hold the old path. Pinned: test: `a_door_registered_before_the_bundle_still_starts` (T1c).

## PRs

Each row is one PR, in order; rows on one line of the order column run side by side.

| Order | PR | Est. lines | Builder | Checked on |
|---|---|---|---|---|
| 1 | T1a bundle layout and `program()` | 450 | Mac session | macOS CI |
| 2 | T1b signing and verify | 400 | Mac session | macOS CI, the Mac (spike) |
| 3 | T1c bridge release | 450 | Mac session | the Mac, a second macOS account |
| 1 | T2a login start per OS | 700 | Linux cloud | three CI jobs, the Windows machine |
| after 2a | T2b the window on Windows and Linux (the sync plan's Task 9b) | 500 | Linux cloud | three CI jobs |
| 1 | T3 secrets (the sync plan's Task 9) | 450 | Linux cloud | three CI jobs |
| 1 | T4 SQLCipher and the keyed opener | 250 | Linux cloud | three CI jobs |
| after 4 | T5a the store | 700 | Linux cloud | three CI jobs |
| after 5a | T5b deletes, expiry, backups, canary | 450 | Linux cloud | three CI jobs |
| after 5a | T6a stretches and gates | 650 | Linux cloud | three CI jobs |
| after 6a, 3, 2a | T6b the capture job, marks, status | 700 | Linux cloud | three CI jobs |
| after 6b | T6c `brain screen` commands | 600 | Linux cloud | three CI jobs |
| after 6c, 1c | T7a macOS probe | 750 | Mac session | the Mac |
| after 7a | T7b permissions, one capturer, older history | 600 | Mac session | the Mac |
| after 6c | T8 Windows probe | 700 | Linux cloud (`cargo check -p brain-platform --target x86_64-pc-windows-msvc`) | Windows CI, the Windows machine |
| after 6c | T9 Linux probe | 650 | Linux cloud | Linux CI under Xvfb |
| after 6c, 2a | T10a `brain-tray` | 600 | Linux cloud | three CI jobs, each machine |
| after 10a | T10b the shortcut | 300 | Linux cloud | three CI jobs, each machine |
| last | T11 the real-screen check | 300 | this lane | the Mac, the Windows machine, a Linux cloud session |

A PR whose numstat passes 800 is cut before review, at a module boundary.

## Not Built

- Reading text and pixels, the model, entries: part 2. Wayland (spec question 4), OCR on Linux, raw search, calls from the tray: spec Not goals.
- The menu bar spec's read guard: dropped by the spec's Container check.

## Live check

- T1b spike on the Mac from a signed build: the first Screen Recording grant is charged to `Brain.app` (decides the launch route); grants and the keychain item survive an update; no prompt after update or while locked; a same-team program of another identifier cannot read the item; whether `codesign --verify --strict --deep -R` applies the requirement to nested code. Owner: this lane, Sat 19 Dec, first.
- T1c: an install of the last bare-binary release updates into the bundle through the bridge release, and the last release's daemon, left running, rereads the new launch agent and layout without failing (`CODING_STANDARDS.md` older daemon). Owner: this lane, on a second macOS account.
- T7a, T8, T9 probes on real desktops: five common apps each, what a password field reports, how each browser shows a private window. Owners: each PR's builder.
- T11: the spec's real-screen check on three machines. Owner: this lane, by Wed 30 Dec.

## Handoffs

- The maintainer: create the App ID `nz.omit.brain` and a Developer ID provisioning profile, add it as release secret `MACOS_PROVISION_PROFILE`, before T1b's spike.
- End-to-end sync: T3 is its Task 9 and T2b its Task 9b, same files, backends and test names; whichever lane starts first builds it and the other consumes it. Tell the sync lane before starting either.

## Library contract

Filled before T1a starts; one table per crate at its pinned version, read from the crate's source. See the tables at the end of this plan.

---

### Task 1a: the bundle layout and `program()`

**Files:**
- Modify: `crates/brain/src/update.rs` (`program(bin: &Path) -> PathBuf` beside `install_dir` and `exe_name`: the bundle's `Contents/MacOS/brain` when `Brain.app` is in the install, else the root binary), `crates/brain/src/runtime.rs` (the library in `Contents/Frameworks` when the binary is in a bundle), `crates/brain/src/{connect,mcp,cli,daemon}.rs` (every `install_dir(..).join(update::exe_name())` through `program`), `crates/brain-repo-rules/tests/source.rs` (new module `source/program.rs` since `source.rs` is past its cap)
- Test: `crates/brain/tests/it/update.rs`

| Test | Shows |
|---|---|
| `program_is_the_bundle_binary_when_there_is_a_bundle` | a made-up install with `Brain.app` gives the bundle path |
| `program_is_the_root_binary_without_one` | old layout unchanged |
| `the_runtime_is_found_in_frameworks_inside_a_bundle` | `runtime::prepare` with the binary under `Contents/MacOS` |
| `every_reader_of_the_binary_path_uses_program` | source scan matching `exe_name()` in any form (qualified, split across lines) outside `update.rs`, and `current_exe()` outside `update.rs`, `runtime.rs` and `mcp.rs`'s `watch_command`; one planted fixture per form fails |

- [ ] Step 1: write the tests; run: fail.
- [ ] Step 2: implement; run `scripts/test.sh`: pass.
- [ ] Step 3: numstat in the PR body; commit `feat: brain finds its binary and runtime inside an app bundle`.

### Task 1b: signing, verify and the profile

**Files:**
- Create: `pkg/Info.plist`, `pkg/brain.entitlements`, `pkg/brain-tray.entitlements`
- Modify: `scripts/sign-macos.sh` (inside out: `Frameworks`, `brain-tray` as `nz.omit.brain.tray`, `brain`, the bundle; writes the profile's expiry date to `Contents/Resources/profile-expires`), `scripts/sign-macos.test.sh`, `crates/brain/src/update.rs` (`meets` checks the bundle), `crates/brain/src/cli.rs` status through a new module `status_profile.rs`, `.github/workflows/release.yml`, `crates/brain-repo-rules/tests/rules.rs` (`the_release_checks_what_an_update_checks`: the new strings), `docs/release.md`
- Test: `crates/brain/tests/it/update.rs`, `crates/brain/tests/it/status.rs`

| Test | Shows |
|---|---|
| `a_bundle_release_verifies_the_bundle` | `meets` passes a signed made-up bundle |
| `a_bundle_signed_by_another_team_is_refused` | requirement mismatch |
| `a_bundle_with_foreign_code_inside_is_refused` | an unsigned or other-team `brain-tray` or library inside |
| `a_bundle_with_a_link_inside_is_refused` | a symlink out of the bundle |
| `an_old_layout_release_still_verifies` | root binary and `lib/` |
| `a_profile_expiring_within_180_days_is_refused` (`sign-macos.test.sh`) | the sign script stops |
| `signing_is_inside_out_and_stapled` (`sign-macos.test.sh`) | order of `codesign` calls, entitlements per binary, `stapler` |
| `status_warns_30_days_before_the_profile_lapses` | reads `profile-expires`; silent at 31 days |

- [ ] Step 1 to 3 as T1a. Step 4: run the spike (Live check); keep the launch route that charged `Brain.app`, and write it into T1c before it starts.

### Task 1c: the bridge release

**Files:**
- Modify: `scripts/build-pkg.sh`, `pkg/scripts/postinstall`, `scripts/postinstall.test.sh`, `scripts/install.sh`, `scripts/install.test.sh`, `scripts/test.sh` and `scripts/push-wake.py` (read the binary and library through the link, not `brain-current/lib`), `.github/workflows/ci.yml` (the `pkg` job builds the bundle layout and asserts `install-dir`), `crates/brain/src/update.rs` (the move), `crates/brain-platform/src/service.rs` (the launch agent runs `program`, with `AssociatedBundleIdentifiers` if T1b's spike chose that route)
- Test: `crates/brain/tests/it/update.rs`, `crates/brain/tests/it/service.rs`

| Test | Shows |
|---|---|
| `the_bridge_release_holds_both_layouts` | root binary, root `lib/` and the bundle |
| `the_root_binary_moves_the_install_into_the_bundle_once` | `~/.local/bin/brain` and the launch agent point into the bundle; a second start changes nothing |
| `the_launch_agent_runs_program` | plist names the bundle binary |
| `a_later_release_keeps_the_root_link` | root `brain` is a link to the bundle binary; root `lib/` gone |
| `a_door_registered_before_the_bundle_still_starts` | an MCP door and a hook registered with the root path start after the later release |

- [ ] Step 1 to 3 as T1a. Step 4: Live check on a second macOS account.

### Task 2a: login start per OS

**Files:**
- Modify: `crates/brain-platform/src/service.rs` becomes `service/{mod,launchd,schtasks,systemd}.rs`: `start`, `stop`, `restart_if_loaded` and the owner check per OS, for two items, `Item::Daemon` and `Item::Tray`; `SUPPORTED` true on all three; `HOW_TO_START` follows. `crates/brain/src/cli.rs` (`start`, `stop`, the update restart through `service`, not `launchctl()`), `crates/brain/tests/it/main.rs` (`confined`), `crates/brain-repo-rules/tests/rules.rs` (the variable list), `ARCHITECTURE.md` "Platforms"
- Test: `crates/brain/tests/it/service.rs`, `crates/brain/tests/it/record.rs`

| Test | Shows |
|---|---|
| `start_on_windows_registers_a_logon_task` | stub `schtasks` via `BRAIN_SCHTASKS`: create with the program and `BRAIN_HOME` |
| `start_on_linux_writes_the_user_unit` | stub `systemctl` via `BRAIN_SYSTEMCTL`: unit file written, `enable --now` |
| `stop_removes_the_item_on_each_os` | one per OS, via its stub |
| `an_update_restarts_the_daemon_on_each_os` | replaces `an_update_outside_macos_restarts_nothing_and_succeeds` |
| `a_scratch_home_never_replaces_the_real_item` | the owner check on each OS |
| `the_tray_item_is_a_second_item` | launchd label `nz.omit.brain.tray` running `Contents/MacOS/brain-tray`; task `brain tray`; XDG autostart file in `BRAIN_XDG_AUTOSTART`'s folder |
| `start_outside_macos_says_so` | removed |
| one per reader: `out.rs` how-to-start line, `cli.rs` `start` and the two `runs_from` checks, `mcp.rs` the hand-over message, `record.rs` both checks | each says start, not "run brain daemon in a terminal" |

- [ ] Step 1 to 3 as T1a. Live check: register, log out and in, stop on the Windows machine.

### Task 2b: the window on Windows and Linux

The sync plan's Task 9b, taken whole if it has landed; otherwise built here to its interface: `dialog::Ask::{Show, Type}` and the yes or no question, a PowerShell window on Windows and `zenity` on Linux (stubs `BRAIN_POWERSHELL`, `BRAIN_ZENITY`, debug only), words on standard input.

**Files:** `crates/brain-platform/src/dialog.rs` into `dialog/{mod,mac,windows,linux}.rs`; `crates/brain-platform/tests/it/dialog.rs`; `confined` and the rules list.

| Test | Shows |
|---|---|
| the sync plan's Task 9b tests, by its names | |
| `can_ask_on_every_desktop` | replaces `assert_eq!(can_ask(), cfg!(target_os = "macos"))` |
| one per reader of `dialog::supported()` or `can_ask()`: `share.rs`, `upgrade.rs`, `hours_cmd.rs` (three), `memory_trim.rs` | each now asks on Windows and Linux |

- [ ] Step 1 to 3 as T1a.

### Task 3: secrets

The sync plan's Task 9, taken whole if it has landed; otherwise built here to it: `keyring-core` with `apple-native-keyring-store` (`protected`, after first unlock, this device only, no cloud sync), `windows-native-keyring-store` (`Local`), `zbus-secret-service-keyring-store`; an owner-only file backs tests only in debug builds with `BRAIN_TEST_SECRETS=1`.

**Interfaces:** `store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()>`, `load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>`, `forget(dirs: &Dirs, name: &str) -> io::Result<()>`; the screen store's key is the item `screen`.

| Test | Shows |
|---|---|
| `a_secret_comes_back_and_is_forgotten`, `two_data_folders_never_share_a_secret`, `a_release_build_with_no_secret_store_refuses` | the sync plan's names |
| `a_same_user_program_reads_the_key_on_windows_and_linux` | pins the `docs/limits.md` bullet this task adds |

- [ ] Step 1 to 3 as T1a. The data protection path on macOS is T1b's Live check.

### Task 4: SQLCipher and the keyed opener

**Files:**
- Modify: `Cargo.toml` (rusqlite adds `bundled-sqlcipher-vendored-openssl`; `bundled` stays, since `ll-core` enables it, and the SQLCipher source wins in `libsqlite3-sys`'s build script), `Cargo.lock`, `crates/brain-index/src/db.rs` (`open_keyed(path, &Migrations, key: &[u8])`: a few lines that call the same private connect as `open`, `Durability::Normal` fixed, so no migration copy is ever written), new `crates/brain-index/src/db/keyed.rs` (the key pragma and the check that the file reads), `crates/brain-index/src/files.rs` (`SCREEN`), `.github/workflows/ci.yml` and `release.yml` (`OPENSSL_SRC_PERL` on Windows), `NOTICE` (SQLCipher, OpenSSL)
- Test: `crates/brain-index/tests/it/db.rs`

| Test | Shows |
|---|---|
| `a_keyed_store_is_unreadable_without_its_key` | plain open fails, bytes hold no schema text |
| `a_wrong_key_is_an_error_naming_the_file` | |
| `a_keyed_store_keeps_no_migration_copy` | no copy folder after a migration |
| `plain_stores_still_open` | every existing store opens unchanged |

- [ ] Step 1 to 3 as T1a. PR body: each CI job's time before and after; over a third more, stop and ask.

### Task 5a: the store

**Files:**
- Create: `crates/brain-screen/` (`lib.rs`, `store.rs` from the port, `types.rs`, `scrub.rs` with the port's `scrub_title` and `scrub_url` only), `crates/brain-screen/migrations/screen/0001_screen.sql`: `screen_segments` (the port's columns plus `stretch_id`, `marked`), `screen_pauses`, `screen_settings`, `screen_purges`, `screen_marks (at)`, `never (kind CHECK (kind IN ('app','site','client','folder')), key, PRIMARY KEY (kind, key))`; no text, link, opt-in, client or changes tables
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), new `source/screen.rs` (`screen_store_has_one_door`)

| Test | Shows |
|---|---|
| the port's store tests that touch only these tables | |
| `screen_store_has_one_door` | only `brain-screen/src/store.rs` names `files::SCREEN`; planted fixture fails |
| `an_unreadable_key_opens_nothing` | `Store::open` errors, no file created |
| `never_holds_four_kinds` | `client` and `folder` rows round-trip |

- [ ] Step 1 to 3 as T1a.

### Task 5b: deletes, expiry, backups and the canary

**Files:**
- Modify: `crates/brain-screen/src/store.rs` (or `store/forget.rs` past the cap), new `crates/brain-platform/src/fs/backup.rs` (`exclude_from_backup(path)`: `NSURLIsExcludedFromBackupKey` on macOS, nothing elsewhere), `docs/limits.md`, README privacy section

| Test | Shows |
|---|---|
| `a_delete_removes_segments_and_marks_in_its_span` | in one transaction |
| `expiry_removes_segments_after_90_days` | store level |
| `the_screen_file_is_out_of_backups` (macOS) | the file and its WAL, not the data folder |
| `screen_metadata_never_leaves` | a canary title, address and app name; every MCP tool, hook and command but `brain screen state`; a byte scan of the data and temp folders |

- [ ] Step 1 to 3 as T1a.

### Task 6a: stretches and gates

**Files:**
- Create: `crates/brain-screen/src/{stretch,gate,rules}.rs`
- Modify: `crates/brain-platform/src/screen/{mod,probe,catalogue}.rs` from the port (`walk.rs` not ported), the catalogue as data per OS

**Interfaces:**
- `Frontmost { bundle_id: String, name: String, pid: i32 }` (the port's).
- `Probe` (the port's minus `window_text` and `ocr_window`, plus `password_focused(&mut self, &Frontmost) -> bool` and `window_id(&mut self, &Frontmost) -> Option<u64>`). T6a owns the trait; T7a, T8, T9 implement it and add no method.
- `Window { app: Frontmost, window_id: Option<u64>, title: Option<String>, url: Option<String>, privacy: Privacy, password_focused: bool }`.
- `Rules::load(store: &Store, directory: &brain_hours::Directory) -> Result<Rules, Unreadable>`; `Unreadable { what: &'static str }` names the source (`never`, `catalogue`, `directory`).
- `gate(&Window, &Rules) -> Result<(), Gated>`; `enum Gated { Paused, Off, Locked, Idle, NoTray, OtherCapturer, SecureInput, Password, Private, UnknownPrivacy, UncataloguedWeb, NoAddress, Never(Kind), Sensitive, Client, Folder, Unreadable, Changed }`.
- `Stretch { id: i64, start: i64, end: Option<i64>, marked: bool }`.

| Test | Shows |
|---|---|
| `a_gated_window_is_never_read`, one case per `Gated` variant | `FakeProbe.calls` stops at the call that gated; tick not `Failed`; mutating a `browser_url` call ahead of the title gate turns it red |
| `the_probe_has_no_text_or_pixel_method` | source scan, planted copy fails |
| `a_window_changed_mid_read_drops_the_sample` | `window_id` or `pid` differs between first and last call |
| `an_unreadable_directory_gates_every_window` | and the never list, and the catalogue |
| `a_client_is_gated_by_domain_name_or_contact_in_the_title` | made-up directory |
| `a_private_folder_in_the_title_is_gated` | |
| `a_stretch_is_one_window` | same scrubbed title, or same host in a browser |
| `a_stretch_closes_after_two_minutes_away` | |
| `a_stretch_closes_on_idle_pause_and_lock` | one case each |
| `a_stretch_closes_at_fifteen_minutes` | |

- [ ] Step 1 to 3 as T1a.

### Task 6b: the capture job, marks and status

**Files:**
- Create: `crates/brain-screen/src/capture.rs` (from the port, metadata only), `crates/brain/src/daemon/screen.rs` (the job; `daemon.rs` only registers it), `crates/brain/src/status_screen.rs`

| Test | Shows |
|---|---|
| `no_tray_no_capture` | lock free, no sample written |
| `a_dead_tray_closes_the_open_segment` | at the last sample |
| `capture_returns_when_the_tray_does` | R9 |
| `a_mark_lands_on_the_stretch_its_time_falls_in` | a `screen_marks` row folded in at the next sample; the daemon's later writes keep `marked` |
| `a_mark_in_a_gated_span_marks_nothing` | and the tray is told once |
| `pause_holds_inside_the_write_transaction` | a pause row written mid-sample stops that sample |
| `the_job_expires_old_segments` | the job calls expiry daily |
| `an_unreadable_key_keeps_capture_off` | Review Focus 3 |
| `status_says_why_capture_is_off` | one case per reason: no yes, no tray, no key, no bus, no display, Wayland, paused |

- [ ] Step 1 to 3 as T1a.

### Task 6c: `brain screen` commands

**Files:**
- Create: `crates/brain/src/screen_cmd.rs`: `on`, `off [--delete]`, `pause --for <d> | --until tomorrow`, `resume`, `forget --last <d> | --today`, `never` and `again` with `--app`, `--site`, `--client <id>`, `--folder <name>`, `mark`, `state`; none prints a title except `state`
- Modify: `crates/brain/src/cli.rs` (the subcommand only)

| Test | Shows |
|---|---|
| `turning_on_asks_once_then_registers_and_starts_the_tray` | stubbed dialog and service |
| `no_way_to_ask_keeps_it_off` | |
| `off_removes_the_tray_item_and_off_delete_empties_the_store` | |
| `resume_after_pause_and_on_after_off_capture_again` | R9 |
| `again_undoes_never_for_each_kind` | R9 |
| `each_tray_menu_line_is_a_command_here` | the spec's menu, line by line |
| `a_client_id_the_directory_does_not_name_is_refused` | |

- [ ] Step 1 to 3 as T1a.

### Task 7a: the macOS probe

**Files:**
- Create: `crates/brain-platform/src/screen/mac/{front,ax,browser,input}.rs`: front app (`NSWorkspace`), title, address and password role (Accessibility), Chrome-family address by AppleScript, secure input, idle, lock; new code following the port's source, each module under 500 lines

| Test (macOS CI, behind fakes of the OS calls) | Shows |
|---|---|
| `an_ax_secure_text_field_is_password_focused` | |
| `secure_input_gates` | |
| `a_chrome_family_address_comes_from_applescript` | stubbed `osascript` |
| `no_accessibility_grant_keeps_capture_off` | |

- [ ] Step 1 to 3 as T1a; Live check on the Mac.

### Task 7b: permissions, one capturer and older history

**Files:**
- Create: `crates/brain-platform/src/screen/mac/permission.rs`, `crates/brain-screen/src/history.rs`

| Test | Shows |
|---|---|
| `permissions_are_asked_after_the_yes_only` | |
| `a_lapsed_screen_recording_grant_is_said_in_the_tray_and_status` | the tray's word and the status line |
| `a_second_capturer_stops_capture` | the port's source's capture running |
| `older_history_moves_once` | a made-up source file; closed rows only; metadata only |
| `a_second_run_moves_nothing` | keyed by source row id |
| `a_missing_or_unreadable_source_is_skipped_and_said` | |

- [ ] Step 1 to 3 as T1a.

### Task 8: the Windows probe

**Files:** `crates/brain-platform/src/screen/windows/{front,uia,input}.rs`

| Test (Windows CI) | Shows |
|---|---|
| `the_foreground_window_is_read` | a test window |
| `a_password_field_gates_the_window` | a test window with a password box, UI Automation `IsPassword` |
| `idle_is_read` | |
| `an_unknown_browser_privacy_gates` | |

- [ ] Step 1 to 3 as T1a; Live check on the Windows machine.

### Task 9: the Linux probe

**Files:**
- Create: `crates/brain-platform/src/screen/linux/{x11,atspi}.rs`
- Modify: `.github/workflows/ci.yml` (Linux job: Xvfb, a D-Bus session with the AT-SPI bus, gnome-keyring, and the packages the Library contract lists)

| Test (under Xvfb) | Shows |
|---|---|
| `the_active_x11_window_is_read` | the test sets `_NET_ACTIVE_WINDOW` and `_NET_WM_NAME` on the root window itself; no window manager runs |
| `no_accessibility_bus_keeps_capture_off` | |
| `no_display_keeps_capture_off` | |
| `a_wayland_session_keeps_capture_off` | `XDG_SESSION_TYPE=wayland` |

- [ ] Step 1 to 3 as T1a.

### Task 10a: `brain-tray`

**Files:**
- Create: `crates/brain-tray/` (binary, `main.rs`: take the lock, build the menu, run each item as a `brain screen` command), `crates/brain-platform/src/gui/tray.rs` behind feature `gui`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), new `source/gui.rs` (`brain_links_no_gui_crate`), `.github/workflows/ci.yml` (every job that builds the workspace gets the Linux packages), `release.yml` and `scripts/build-pkg.sh` (a separate `cargo build -p brain-tray` on three OSes, into `Brain.app/Contents/MacOS` on macOS), `scripts/install.ps1`, `scripts/windows-runtime.py` (a second binary; `install.sh` copies the folder whole and needs no change, its test checks it)

| Test | Shows |
|---|---|
| `a_second_tray_exits` | headless: the lock is taken before any GUI call |
| `quitting_the_tray_frees_the_lock` | headless |
| `each_menu_item_runs_its_command` | the spec's list, words and commands |
| `no_tray_host_says_why` | Linux |
| `brain_links_no_gui_crate` | as the Global Constraint |
| `the_install_carries_brain_tray` | `install.test.sh` and the Windows script |

- [ ] Step 1 to 3 as T1a.

### Task 10b: the shortcut

**Files:** `crates/brain-platform/src/gui/hotkey.rs`, `crates/brain-tray/src/main.rs`

| Test | Shows |
|---|---|
| `the_shortcut_registers_and_runs_mark` | per OS key |
| `a_taken_shortcut_is_said_once_and_the_menu_item_still_marks` | |

- [ ] Step 1 to 3 as T1a.

### Task 11: the real-screen check

**Files:** `scripts/screen-check.sh`, `scripts/screen-check.ps1`, `scripts/screen-check/` (made-up payment, password and private-window pages)

- [ ] Step 1: the script runs spec section 7's steps, each printing `reached <n>` and pass or fail, counts only; on Linux it starts Xvfb, an AT-SPI bus, a tray host and gnome-keyring first. It times a mark from the click to its `screen_marks` row (Done means 5).
- [ ] Step 2: run on the Mac, the Windows machine and a Linux cloud session through the real install path; ledger `Live check: real screen <machine>: <result>`.
- [ ] Step 3: commit `test: a real-screen check for screen capture on three machines`.

## Library contract tables
