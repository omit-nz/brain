# Screen context 1: capture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain records what is on screen as encrypted segments on macOS, Windows and Linux, shows it in a tray, and ships on macOS as a signed `Brain.app`.

**Architecture:** `brain-screen` (new crate, in `LAYERS` between `brain-hours` and `brain-release`) holds the store, stretches and gates as plain Rust tested with the port's fake probe. Probes, dialog, login start and the tray live in `brain-platform`, the tray and shortcut behind a `gui` feature only `brain-tray` enables. `brain-tray` is a binary that holds `tray.lock` and acts only through `brain screen` commands.

**Tech Stack:** Rust 2024; rusqlite `bundled-sqlcipher-vendored-openssl` with `functions`; `objc2` 0.6 family (macOS); `windows` (Windows); `x11rb`, `atspi` (Linux); `tray-icon`, `global-hotkey` (feature `gui`).

**Spec:** `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`

## Container check

The spec's stands. No new store or cache; the one new process is `brain-tray`.

## Global Constraints

- No pixel, window text or OCR text in anything brain writes. Guard: test: `screen_text_never_leaves` (T5).
- Part 1 reads no window text and takes no pixels. Guard: test: `part_one_never_reads_text` (T6): the fake probe panics on `window_text` and `ocr_window`.
- A gated window is never read beyond its metadata. Guard: test: `a_gated_window_is_never_read` (T6).
- Capture only while `brain-tray` holds its lock. Guard: test: `no_tray_no_capture` (T6).
- Platform code in one crate. Guard: test: `platform_code_lives_in_one_crate` (existing, `crates/brain-repo-rules/tests/source.rs:436`).
- `brain` links no GUI library. Guard: test: `brain_links_no_gui_crate` (T10), reading `cargo metadata` features for `brain`, with a planted manifest that enables `gui` and must fail.
- One opener, one door. Guard: test: `one_connection_opener` (existing), test: `screen_store_has_one_door` (T5).
- Every external tool a test stubs is isolated. Guard: test: `confined_isolates_external_binaries` (existing, `crates/brain-repo-rules/tests/rules.rs:766`), extended in T2 and T3 for `schtasks`, `systemctl`, `zenity`.
- Every PR at most 800 lines of source and config; no file grows past 500 (a file already past it gets the new code in a new module). Checked in each PR body by `git diff --numstat` and by review; the repo has no size test.
- Made-up fixtures only. Guard: the push's public words check.

**Codebase care**
- Layering: `ARCHITECTURE.md` "Layers"; `LAYERS` at `crates/brain-repo-rules/tests/source.rs:9-20`.
- Patterns: the opener `db::open(path, &Migrations, Durability)` (`crates/brain-index/src/db.rs:78-82`); daemon jobs by interval and `Instant` (`crates/brain/src/daemon.rs:51-73`); `brain_platform::fs::Lock` (`crates/brain-platform/src/fs.rs:514-516`); a stub named by an env var for an OS tool, as `BRAIN_LAUNCHCTL`.
- Invariants:
  - Fail closed on an unreadable directory, never list, catalogue, key, tray, bus or display. Binds: T3, T6, T7, T8, T9, T10.
  - A delete or pause holds inside the write transaction. Binds: T5, T6.
  - The install folder's binary path has one reader: `brain_platform::service::program()`. Binds: T1.
- Registry: R11 binds T7, T8, T9; R9 binds T6, T10; R13 binds T5.
- Docs: `ARCHITECTURE.md` (crates, `brain-tray`, Platforms), `docs/release.md`, `docs/limits.md`, README planned lines.

## Review Focus

1. The tray dies mid-stretch: the open segment closes at the last sample. Pinned in T6: test: `a_dead_tray_closes_the_open_segment`.
2. Two trays: the second exits. Pinned in T10: test: `a_second_tray_exits`.
3. The key is refused after an update: capture stays off and `brain status` says why. Pinned in T3: test: `an_unreadable_key_keeps_capture_off`.
4. A window that changes while it is read. Pinned in T6: test: `a_window_changed_mid_read_drops_the_sample`.
5. Turning `dialog::supported()` on for Windows and Linux: every caller that asked "is there a window" now opens one. Pinned in T2: a test per caller (below).

## Second executor

- T7 (macOS) builds and is checked on the Mac. T8 and T9 build in a Linux cloud session; T8 is checked on the Windows machine and by the Windows CI job. CI's Linux job gains Xvfb, a D-Bus session, gnome-keyring and GTK 3 (T9 edits `.github/workflows/ci.yml`).

## Not Built

- Reading text and pixels, the model, entries: part 2. OCR on Linux, pixels on Wayland, raw search, calls from the tray: spec Not goals.

## Live check

- T1 spike on the Mac from a signed build: the first Screen Recording grant is charged to `Brain.app` (decides the launch route); grants and the keychain item survive an update; no prompt after update or while locked; a same-team program of another identifier cannot read the item. Owner: this lane, Sat 19 Dec, first.
- T1: an install of the last bare-binary release updates into the bundle through the bridge release. Owner: this lane, on a second macOS account.
- T7, T8, T9 probes on real desktops: five common apps each, what a password field reports, how each browser shows a private window. Owners: each slice's builder.
- T11: the spec's real-screen check on three machines. Owner: this lane, by Wed 30 Dec.

## Handoffs

- The maintainer: create the App ID `nz.omit.brain` and a Developer ID provisioning profile, add it as release secret `MACOS_PROVISION_PROFILE`, before T1's spike.
- End-to-end sync: T3 and T2 build to its Task 9 (`secret`) and Task 9b (`dialog`) interfaces; whichever lands first, the other consumes. Tell the sync lane before starting either.

## Library contract

One table each, read from the crate's source at the pinned version, written in the task before code: `tray-icon` (loop thread per OS, Linux load needs), `global-hotkey` (taken key, Wayland), `atspi` (no bus), `x11rb` (no display), `security-framework` (data protection keychain options), `objc2-screen-capture-kit` is part 2's.

---

### Task 1: Brain.app, the bridge release and the spike

**Files:**
- Create: `pkg/Info.plist`, `pkg/brain.entitlements`
- Modify: `scripts/sign-macos.sh`, `scripts/sign-macos.test.sh`, `scripts/build-pkg.sh`, `pkg/scripts/postinstall`, `.github/workflows/release.yml`, `crates/brain/src/update.rs`, `crates/brain/src/runtime.rs` (the library in `Contents/Frameworks` or `lib/`), `crates/brain-platform/src/service.rs` (`program()`), `crates/brain/src/connect.rs`, `crates/brain/src/mcp.rs`, `crates/brain/src/cli.rs`, `crates/brain/src/daemon.rs` (every `install_dir(..).join(exe_name())`: `connect.rs:20`, `mcp.rs:82,137,2130`, `cli.rs:1755,1808,1822`, `daemon.rs:517`, each through `program()`), `docs/release.md`
- Test: `crates/brain/tests/it/update.rs`, `crates/brain/tests/it/service.rs`

- [ ] **Step 1:** Tests: `a_bundle_release_verifies_the_bundle`; `a_bundle_signed_by_another_team_is_refused`; `a_bundle_with_a_link_inside_is_refused`; `an_old_layout_release_still_verifies`; `the_bridge_release_holds_both_layouts`; `the_root_binary_moves_the_install_into_the_bundle_once`; `the_launch_agent_runs_program`; `every_reader_of_the_binary_path_uses_program` (a source scan for `join(exe_name())` outside `service.rs`); in `sign-macos.test.sh`, signing is inside out with the entitlements and stapled, and `a_profile_expiring_within_180_days_is_refused`.
- [ ] **Step 2:** Run: fail.
- [ ] **Step 3:** Implement per spec section 1; `brain status` warns from 30 days before the installed profile lapses.
- [ ] **Step 4:** Pass. Run the spike; keep the launch route that charged `Brain.app`.
- [ ] **Step 5:** Commit `feat: brain ships on macOS as a signed, stapled Brain.app`.

### Task 2: Login start and the window on Windows and Linux

**Files:**
- Modify: `crates/brain-platform/src/service.rs`, `crates/brain-platform/src/dialog.rs` (to the sync plan's Task 9b interface), `crates/brain-repo-rules/tests/rules.rs`, `ARCHITECTURE.md` "Platforms"
- Test: `crates/brain/tests/it/service.rs`, and the callers of `dialog::supported()` and `service::SUPPORTED`: `share.rs`, `upgrade.rs`, `hours_cmd.rs`, `memory_trim.rs`, `mcp.rs`

- [ ] **Step 1:** Tests: `start_on_windows_registers_a_logon_task` (stub `schtasks` via `BRAIN_SCHTASKS`), `start_on_linux_writes_the_user_unit_and_autostart` (stub `systemctl` via `BRAIN_SYSTEMCTL`), `no_way_to_ask_keeps_it_off`; one test per caller above that on Windows and Linux it now asks where it used to say macOS only. Replace `start_outside_macos_says_so`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: brain starts at login and can ask yes or no on Windows and Linux`.

### Task 3: Secrets per OS

**Files:**
- Create: `crates/brain-platform/src/secret.rs` (or take it from the sync plan's Task 9 if that lands first)

**Interfaces:**
- Produces: `store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()>`, `load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>`, `forget(dirs: &Dirs, name: &str) -> io::Result<()>`.

- [ ] **Step 1:** Tests that run the real store on each CI OS (DPAPI on Windows; gnome-keyring on Linux; on macOS CI, the login keychain of a temporary keychain file, the data protection path being the Live check): `a_stored_secret_loads_back`, `forget_removes_it`, `two_data_folders_do_not_share_a_secret`, `no_secret_service_is_unsupported`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: secrets are kept in the OS key store, per data folder`.

### Task 4: SQLCipher and the keyed opener

**Files:**
- Modify: `Cargo.toml` (`bundled-sqlcipher-vendored-openssl`, `functions` kept), `crates/brain-index/src/db.rs` (a `key: Option<&[u8]>` reaching `open`, in a new module beside it since `db.rs` is past 500 lines)

- [ ] **Step 1:** Tests: `a_keyed_store_is_unreadable_without_its_key`, `plain_stores_still_open` (every existing store opens unchanged).
- [ ] **Step 2 to 4:** fail, implement, pass on three OSes. PR body: each CI job's time before and after; over a third more, stop and ask.
- [ ] **Step 5:** Commit `feat: brain's opener can key a store with SQLCipher`.

### Task 5: The store

**Files:**
- Create: `crates/brain-screen/` with the port's `store.rs`, `never.rs` (a `client` kind added), `types.rs`, `clean.rs` split in two modules (scrub rules, scrub runner) to stay under 500 lines, scrub fixtures; migration `NNNN_screen` (the next free number) with `screen_segments` plus `stretch_id` and `marked`, `screen_pauses`, `screen_settings`, `screen_purges`, `never`; no text or client tables
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`, `screen_store_has_one_door`)

- [ ] **Step 1:** Tests: the port's store tests; `screen_store_has_one_door`; `a_wrong_key_names_the_file`; `a_delete_removes_segments_in_its_span`; `expiry_removes_segments_after_90_days`; `the_store_folder_is_out_of_backups` (macOS); `screen_text_never_leaves` (canary in title, address, app name; every MCP tool, hook and command; byte scan of the data and temp folders).
- [ ] **Step 2 to 4:** fail, port, pass.
- [ ] **Step 5:** Commit `feat: the encrypted screen store`.

### Task 6: Stretches, gates and the capture job

**Files:**
- Create: `crates/brain-screen/src/{capture,stretch,gate}.rs`; `crates/brain/src/screen_cmd.rs` (`on`, `off [--delete]`, `pause`, `resume`, `forget`, `never`, `again`, `mark`, `state`)
- Modify: `crates/brain-platform/src/screen/` (the port's `probe.rs`, `walk.rs`; the catalogue as data per OS), `crates/brain/src/daemon.rs` (a capture job module), the `brain status` code in `crates/brain/src/cli.rs` (screen state and why it is off)

**Interfaces:**
- Produces: `Window { app: Frontmost, title, url, privacy, password_focused }`; `Rules::load(store, directory) -> Result<Rules, Unreadable>`; `gate(&Window, &Rules) -> Result<(), Gated>`; `Stretch { id, start, end, marked }`.

- [ ] **Step 1:** Tests: `a_gated_window_is_never_read` (one case per spec section 3 line), `part_one_never_reads_text`, `a_window_changed_mid_read_drops_the_sample`, `an_unreadable_directory_gates_every_window`, `no_tray_no_capture`, `a_dead_tray_closes_the_open_segment`, `a_stretch_closes_after_two_minutes_away`, `a_stretch_closes_at_fifteen_minutes`, `a_mark_sets_the_current_stretch_within_a_second`, `a_mark_on_a_gated_window_marks_nothing`, `pause_holds_inside_the_write_transaction`, `status_says_why_capture_is_off`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: stretches, the gates and the daemon's capture job`.

### Task 7: macOS probe (on the Mac)

**Files:**
- Create: `crates/brain-platform/src/screen/mac/` (front app, Accessibility title and address, Chrome family by AppleScript, secure input, idle, lock, permissions), new code following the port's source; one module per concern, each under 500 lines

- [ ] **Step 1:** Tests on the macOS CI job behind fakes: `permissions_are_asked_after_the_yes_only`, `a_lapsed_screen_recording_grant_is_said`, `a_second_capturer_stops_capture`, `older_history_moves_once` (made-up source file).
- [ ] **Step 2 to 4:** fail, implement, pass. Live check on the Mac.
- [ ] **Step 5:** Commit `feat: screen capture on macOS`.

### Task 8: Windows probe

**Files:**
- Create: `crates/brain-platform/src/screen/windows.rs`

- [ ] **Step 1:** Tests on the Windows CI job: `a_password_field_gates_the_window` (a test window with a password box), `idle_is_read`, `an_unknown_browser_privacy_gates`.
- [ ] **Step 2 to 4:** fail, implement, pass. Live check on the Windows machine.
- [ ] **Step 5:** Commit `feat: screen capture on Windows`.

### Task 9: Linux probe

**Files:**
- Create: `crates/brain-platform/src/screen/linux.rs`
- Modify: `.github/workflows/ci.yml` (Linux job: Xvfb, D-Bus session, gnome-keyring, GTK 3, libayatana-appindicator)

- [ ] **Step 1:** Tests under Xvfb: `the_active_x11_window_is_read`, `no_accessibility_bus_keeps_capture_off`, `no_display_keeps_capture_off`, `a_wayland_browser_is_gated`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: screen capture on Linux`.

### Task 10: brain-tray and the shortcut

**Files:**
- Create: `crates/brain-tray/` (binary), `crates/brain-platform/src/gui/{tray,hotkey}.rs` behind feature `gui`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`, `brain_links_no_gui_crate`), `.github/workflows/release.yml` and `scripts/build-pkg.sh` (a separate `cargo build -p brain-tray` on three OSes; into `Brain.app/Contents/MacOS` on macOS)

- [ ] **Step 1:** Tests: `a_second_tray_exits`, `quitting_the_tray_frees_the_lock`, `each_item_runs_its_brain_screen_command` (items and words as spec section 5), `no_tray_host_says_why`, `brain_links_no_gui_crate`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: brain-tray shows screen context and marks a moment`.

### Task 11: The real-screen check

**Files:**
- Create: `scripts/screen-check.sh`, `scripts/screen-check.ps1`, `scripts/screen-check/` (made-up payment, password and private-window pages)

- [ ] **Step 1:** The script runs spec section 7's steps, each printing `reached <n>` and pass or fail, counts only; on Linux it starts Xvfb, an AT-SPI bus, a tray host and gnome-keyring first.
- [ ] **Step 2:** Run on the Mac, the Windows machine and a Linux cloud session through the real install path; ledger `Live check: real screen <machine>: <result>`.
- [ ] **Step 3:** Commit `test: a real-screen check for screen capture on three machines`.
