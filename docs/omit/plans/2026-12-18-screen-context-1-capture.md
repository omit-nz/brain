# Screen context 1: capture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain records what is on screen as encrypted segments on macOS, Windows and Linux, shows it in a tray, and ships on macOS as a signed `Brain.app`.

**Architecture:** `brain-screen` (new crate between `brain-hours` and `brain-release` in `LAYERS`) holds the store, stretches and gates as plain Rust tested with the port's fake probe. Probes, key store, dialog, login start, power and the tray's lock live in `brain-platform`. `brain-tray` is a second binary that holds `tray.lock` and acts only through `brain screen` commands.

**Tech Stack:** Rust 2024; rusqlite `bundled-sqlcipher-vendored-openssl`; `objc2` 0.6 family on macOS; `windows` on Windows; `x11rb` and `atspi` on Linux; `security-framework` 3; `secret-service`; `tray-icon`; `global-hotkey`.

**Spec:** `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`

## Container check

The spec's `## Container check` stands: the port's store, loop, gates, scrub and `Probe`; the menu bar spec's menu, deletes, expiry, one capturer, read guard and canary; `hours.db`; `brain_platform::fs::Lock`; `brain_platform::dialog`. New: the bundle, `brain-tray`, a dialog and login start on Windows and Linux. No new store or cache.

## Global Constraints

- No pixel, window text or OCR text in anything brain writes. Guard: test: `screen_text_never_leaves` (T4), which also scans the data and temp folders for the canary.
- "A gated window (section 3) is never read beyond its metadata." (spec:29) Guard: test: `a_gated_window_is_never_read` (T5), one case per gate.
- "Capture runs only while `brain-tray` holds its lock." (spec:30) Guard: test: `no_tray_no_capture` (T5).
- Platform code only in `brain-platform`. Guard: test: `platform_code_lives_in_brain_platform` (existing).
- One opener and one door for the store. Guard: test: `one_connection_opener` (existing), test: `screen_store_has_one_door` (T4).
- No `brain` dependency on a GUI library. Guard: test: `brain_links_no_gui_crate` (T9), a manifest check that `tray-icon` and `global-hotkey` appear only in `brain-tray`.
- Every PR at most 800 lines of source and config; no file past 500. Guard: the repo's size check.
- Made-up fixtures only. Guard: the push's public words check.

**Codebase care**
- Layering: `ARCHITECTURE.md` "Layers"; `LAYERS` at `crates/brain-repo-rules/tests/source.rs:9-20`.
- Patterns: `brain_index::db` the one opener (`crates/brain-index/src/db.rs:78`); daemon jobs by interval and `Instant` (`crates/brain/src/daemon.rs:51-73`); `brain_platform::fs::Lock` (`crates/brain-platform/src/fs.rs:514-516`); one window, `dialog::ask` (`crates/brain-platform/src/dialog.rs:32-48`).
- Invariants:
  - Fail closed on an unreadable directory, never list, catalogue, key, tray or bus. Prevents: capture on a partial picture. Binds: T5, T6, T7, T8, T9.
  - A delete removes segments and waiting text in its span in one transaction, and pause holds inside the write transaction (menu bar spec). Prevents: a write after a delete or pause. Binds: T4, T5.
- Registry: R11 binds T6, T7, T8 (probe output from other programs); R9 binds T5, T9 (pause, off, no tray each have a tested way out); R13 binds T4 (deletes).
- Docs that move: `ARCHITECTURE.md`, `docs/release.md`, `docs/limits.md` (key on Windows and Linux, paging, Wayland), README planned lines.

## Review Focus

1. The tray dies mid-stretch: the open segment closes at the last sample and nothing is written after. Pinned in T5: test: `a_dead_tray_closes_the_open_segment`.
2. Two `brain-tray` started: the second exits, the first keeps the lock. Pinned in T9: test: `a_second_tray_exits`.
3. The key store says no after an update (keychain prompt refused): capture stays off, `brain status` says why. Pinned in T3: test: `an_unreadable_key_keeps_capture_off`.
4. A window that changes while it is read. Pinned in T5: test: `a_window_changed_mid_read_drops_the_sample`.
5. The directory unreadable mid-day. Pinned in T5: test: `an_unreadable_directory_gates_every_window`.

## Second executor

- T6, T7 and T8 build in a Linux cloud session against the trait; CI's three OS jobs run the unit tests; what only a real desktop shows is in `## Live check`.

## Not Built

- Reading text and pixels, the model, entries: part 2 (spec Not goals).
- OCR on Linux, pixels on Wayland, raw screen search, calls from the tray: spec Not goals.
- The menu bar spec's Swift app: spec section 5.

## Live check

- T1 spike on the Mac from a signed build: first grant charged to `Brain.app` (decides the launch route); grants and keychain item survive an update; no prompt after update or while locked; a same-team, other-identifier program cannot read the item. Owner: this lane, Sat 19 Dec, first.
- T6, T7, T8 probes on their machines: five common apps each, walk time, what a password field reports, how each browser shows a private window. Owner: each slice's builder, on the Mac, the Windows VPS and a Linux desktop.
- T10: the spec's real-screen check on three machines. Owner: this lane, before landing, by Wed 30 Dec.

## Handoffs

- End-to-end sync Task 9 consumes T3's `secret::{store, load, forget}`: tell the sync lane when T3 merges.
- The hours lane: T5 replaces the hours filter list with the spec's section 3 list; tell them before it merges.

## Library contract

Read at execution from each crate's source at the pinned version, one table each, before the task that wraps it: `tray-icon` (which thread owns the loop on each OS; what Linux needs at load), `global-hotkey` (a taken key; Wayland), `atspi` (no bus), `secret-service` (no daemon), `x11rb` (no display).

---

### Task 1: Brain.app, the bridge release and the spike

**Files:**
- Create: `pkg/Info.plist`, `pkg/brain.entitlements`
- Modify: `scripts/sign-macos.sh`, `scripts/sign-macos.test.sh`, `.github/workflows/release.yml`, `crates/brain/src/update.rs`, `crates/brain-platform/src/service.rs`, `scripts/install.sh`, `scripts/install.test.sh`, `docs/release.md`
- Test: `crates/brain/tests/it/update.rs`, `crates/brain/tests/it/service.rs`

- [ ] **Step 1:** Tests: in `sign-macos.test.sh`, the bundle is signed inside out with the entitlements and stapled, and `a_profile_expiring_within_180_days_is_refused`; in `update.rs` tests, `an_old_layout_release_still_verifies` (root `brain` and `lib/`), `a_bundle_release_verifies_the_bundle`, `the_bridge_release_holds_both_layouts`; in `service.rs`, `the_launch_agent_runs_the_bundle`.
- [ ] **Step 2:** Run: fail.
- [ ] **Step 3:** `Info.plist`: identifier `nz.omit.brain`, executable `brain`, `LSUIElement` true, `LSMinimumSystemVersion` 14.0. Entitlements: application identifier and `keychain-access-groups` `<team>.nz.omit.brain`. The archive holds `Brain.app` and, for this one release, the root `brain` and `lib/`. The updater prefers the bundle and checks it with `codesign --verify --strict --deep` and the existing team requirement.
- [ ] **Step 4:** Pass. Run the Live check spike; record which launch route charged `Brain.app`, and keep that one.
- [ ] **Step 5:** Commit `feat: brain ships on macOS as a signed, stapled Brain.app`.

### Task 2: Login start and the window on Windows and Linux

**Files:**
- Modify: `crates/brain-platform/src/service.rs` (Task Scheduler at logon; `systemd --user` unit and XDG autostart for `brain-tray`), `crates/brain-platform/src/dialog.rs` (`MessageBoxW`; the desktop portal or `zenity` question; `supported()` true where one exists)
- Test: `crates/brain/tests/it/service.rs`

- [ ] **Step 1:** Tests: `start_on_windows_registers_a_logon_task` (against a `schtasks` stub named by an env var, as `BRAIN_LAUNCHCTL` does), `start_on_linux_writes_the_user_unit_and_autostart`, `no_way_to_ask_keeps_it_off`.
- [ ] **Step 2 to 4:** fail, implement, pass. Replace `start_outside_macos_says_so`; its readers are the service tests and `ARCHITECTURE.md` "Platforms", both updated.
- [ ] **Step 5:** Commit `feat: brain starts at login and can ask yes or no on Windows and Linux`.

### Task 3: Secrets per OS

**Files:**
- Create: `crates/brain-platform/src/secret.rs` and `secret/{mac,windows,linux,file}.rs`

**Interfaces:**
- Produces: `pub fn store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()>`, `pub fn load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>`, `pub fn forget(dirs: &Dirs, name: &str) -> io::Result<()>`. macOS data protection keychain, after first unlock, this device only, account carrying a hash of the data folder. Windows DPAPI. Linux Secret Service; none is `Unsupported`. `BRAIN_TEST_SECRETS=1` in debug builds: an owner-only file.

- [ ] **Step 1:** Tests: `a_stored_secret_loads_back`, `forget_removes_it`, `two_data_folders_do_not_share_a_secret`, `no_secret_service_is_unsupported`, `an_unreadable_key_keeps_capture_off`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: secrets are kept in the OS key store, per data folder`.

### Task 4: The store

**Files:**
- Create: `crates/brain-screen/` from `origin/menu-bar-1a-store`: `Cargo.toml`, `src/{lib,store,never,clean,types}.rs`, `migrations/0001_screen.sql` without `screen_text`, `screen_links` and the client tables, their tests and scrub fixtures
- Modify: `Cargo.toml` (rusqlite feature), `crates/brain-index/src/db.rs` (`open_keyed` from the port), `crates/brain-repo-rules/tests/source.rs` (`LAYERS`; `screen_store_has_one_door`)

- [ ] **Step 1:** Port the store tests; add `screen_store_has_one_door`, `a_wrong_key_names_the_file`, `a_delete_removes_segments_in_its_span`, `screen_text_never_leaves` (fake probe canary in title, address, app name; every MCP tool, hook and command; byte scan of data and temp folders).
- [ ] **Step 2 to 4:** fail, port, pass on three OSes. PR body states each CI job's time before and after; over a third more, stop and ask.
- [ ] **Step 5:** Commit `feat: the encrypted screen store`.

### Task 5: Stretches, gates and the capture job

**Files:**
- Create: `crates/brain-screen/src/{capture,stretch,gate}.rs` (capture from the port)
- Modify: `crates/brain-platform/src/screen/` (`probe.rs`, `walk.rs` from the port; the catalogue as data per OS), `crates/brain/src/daemon.rs` (the capture job)
- Create: `crates/brain/src/screen_cmd.rs` (`on`, `off [--delete]`, `pause`, `resume`, `forget`, `never`, `again`, `mark`, `state`)

**Interfaces:**
- Produces: `Stretch { id, start, end, app, title, host, private, marked }`; `gate(&Window, &Rules) -> Result<(), Gated>` in spec section 3's order; `Rules::load(..) -> Result<Rules, Unreadable>`.

- [ ] **Step 1:** Tests: `a_gated_window_is_never_read`, `a_window_changed_mid_read_drops_the_sample`, `an_unreadable_directory_gates_every_window`, `no_tray_no_capture`, `a_dead_tray_closes_the_open_segment`, `a_stretch_closes_after_two_minutes_away`, `a_stretch_closes_at_fifteen_minutes`, `a_mark_sets_the_current_stretch`, `a_mark_on_a_gated_window_marks_nothing`, `pause_holds_inside_the_write_transaction`, `hours_reads_the_one_gate_list`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: stretches, the gates and the daemon's capture job`.

### Task 6: macOS probe

**Files:**
- Create: `crates/brain-platform/src/screen/mac/{mod,ax,browser,system,permissions}.rs`, ported from the port's source; Vision OCR waits for part 2
- Modify: the screen commands T5 creates (permissions after the yes; one capturer; moving older history, menu bar calls 1 and 4)

- [ ] **Step 1:** Tests behind fakes: `permissions_are_asked_after_the_yes_only`, `a_second_capturer_stops_capture`, `older_history_moves_once` (made-up source file in a scratch folder; counts match).
- [ ] **Step 2 to 4:** fail, implement, pass. Live check on the Mac.
- [ ] **Step 5:** Commit `feat: screen capture on macOS`.

### Task 7: Windows probe

**Files:**
- Create: `crates/brain-platform/src/screen/windows.rs` (front window, UI Automation title, address and `IsPassword`; `GetLastInputInfo`; session lock)

- [ ] **Step 1:** Tests on the Windows CI job: `a_password_field_gates_the_window` (a test window with a password box), `idle_is_read`.
- [ ] **Step 2 to 4:** fail, implement, pass. Live check on the Windows VPS.
- [ ] **Step 5:** Commit `feat: screen capture on Windows`.

### Task 8: Linux probe

**Files:**
- Create: `crates/brain-platform/src/screen/linux.rs` (EWMH active window; AT-SPI focus, address, password role; XScreenSaver idle; logind lock)

- [ ] **Step 1:** Tests on the Linux CI job under Xvfb: `the_active_x11_window_is_read`, `no_accessibility_bus_keeps_capture_off`, `no_display_keeps_capture_off`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: screen capture on Linux`.

### Task 9: brain-tray and the shortcut

**Files:**
- Create: `crates/brain-tray/` (binary; `tray-icon`, `global-hotkey`), added to `LAYERS` above `brain`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`brain_links_no_gui_crate`), release packing for the second binary on three OSes

- [ ] **Step 1:** Tests: `a_second_tray_exits`, `quitting_the_tray_frees_the_lock`, `each_item_runs_its_brain_screen_command` (menu items and their words as spec section 5), `brain_links_no_gui_crate`.
- [ ] **Step 2 to 4:** fail, implement, pass.
- [ ] **Step 5:** Commit `feat: brain-tray shows screen context and marks a moment`.

### Task 10: The real-screen check

**Files:**
- Create: `scripts/screen-check.sh`, `scripts/screen-check.ps1`, `scripts/screen-check/` (made-up payment, password and private-window pages)

- [ ] **Step 1:** The script runs spec section 7's steps, each printing `reached <n>` and pass or fail, counts only; on Linux it starts Xvfb, an AT-SPI bus, a tray host and gnome-keyring first.
- [ ] **Step 2:** Run on the Mac, the Windows VPS and a Linux cloud session through the real install path; ledger `Live check: real screen <machine>: <result>`.
- [ ] **Step 3:** Commit `test: a real-screen check for screen capture on three machines`.
