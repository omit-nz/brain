# Screen context 1: capture Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use omit:executing-plans (the default) or omit:subagent-driven-development (only when your human partner chooses it) to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** brain records what is on screen as encrypted segments on macOS, Windows and Linux (X11), shows it in a tray, and ships on macOS as a signed `Brain.app`.

**Architecture:** `brain-screen` (new crate, in `LAYERS` between `brain-hours` and `brain-release`) holds the store, stretches, gates and marks as plain Rust tested with the port's fake probe. Probes, dialog, login start, the tray and the shortcut live in `brain-platform`, the last two behind a `gui` feature only `brain-tray` enables. `brain-tray` (new binary crate, in `LAYERS` beside `brain`) holds `tray.lock` and acts only through `brain screen` commands.

**Tech Stack:** Rust 2024; rusqlite `bundled-sqlcipher-vendored-openssl` with `functions`; `keyring-core` with the three store crates (the sync plan's Task 9); `objc2` 0.6 family (macOS); `windows` (Windows, UI Automation); `x11rb`, `atspi` (Linux); `tray-icon` 0.28 (its `ksni` backend on Linux, no GTK), `global-hotkey` 0.11 (feature `gui`).

**Spec:** `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`. Written against `origin/main` at `d7186f09`; cites are symbols, with lines only where a symbol is ambiguous.

## Container check

The spec's stands. No new cache; the one new store is the keyed screen file (`files::SCREEN`); the one new process is `brain-tray`.

## Global Constraints

- Part 1 has no code that reads window text or pixels: the `Probe` trait carries no `window_text` or `ocr_window` (the port's are not ported) and `brain-screen` has no text scrub. Guard: test: `no_screen_code_reads_text_or_pixels` (T6p): a scan of every file under `crates/brain-platform/src/screen/` and `crates/brain-screen/src/` for `window_text`, `ocr_window`, `kAXValueAttribute`, `TextPattern`, `get_text`, `SCScreenshotManager`, `CGWindowListCreateImage`, `Windows.Graphics.Capture`, `GraphicsCaptureItem`, with one planted file per name that must fail. Each probe task adds its platform's pixel and text reads to the list with a planted test (T8: `BitBlt`, `StretchBlt`, `GetDIBits`, `PrintWindow`; T9: AT-SPI Text, X11 image reads, the Wayland screenshot and screencast interfaces).
- A gated window is never read past the stage that gated it. Guard: test: `a_gated_window_is_never_read` (T6a), asserting on `FakeProbe.calls`, never on a panic: the port's `tick` catches panics into `Tick::Failed`.
- No title, address or app name of a sample reaches any door (MCP tool, hook, command output, `brain screen state` included) nor any file in plain text; the tray names the front app and site from its own probe, never from the store. Guard: test: `screen_metadata_never_leaves` (T6c).
- Capture only while `brain-tray` holds its lock. Guard: test: `no_tray_no_capture` (T6b).
- Platform code in one crate. Guard: test: `platform_code_lives_in_one_crate` (existing, `source.rs`).
- `brain` links no GUI library. Guard: test: `brain_links_no_gui_crate` (T10a): runs `cargo tree --locked -p brain -e normal,features` (the form `ci.yml` already uses) and fails on `brain-platform feature "gui"`, `tray-icon`, `global-hotkey`, `gtk`, `muda`; a planted output naming each must fail.
- One opener. Guard: test: `one_connection_opener` (existing; `db.rs` alone calls `Connection::open`).
- One door to the screen store: only `crates/brain-screen/src/store.rs` opens `files::SCREEN`. Guard: test: `screen_store_has_one_door` (T5a).
- A test stub for an OS tool is read only in debug builds, and every test isolates it. Guard: test: `confined_isolates_external_binaries` (existing), extended for `BRAIN_SCHTASKS`, `BRAIN_SYSTEMCTL` (T2a), `BRAIN_POWERSHELL`, `BRAIN_ZENITY` (T2b), `BRAIN_OSASCRIPT` (T7a); test: `new_tool_stubs_are_debug_only` (T2a, a source scan: every `BRAIN_` stub name but `BRAIN_LAUNCHCTL`, `BRAIN_OPEN`, `BRAIN_AGY` is read under `cfg(debug_assertions)` only; a planted release read fails). `BRAIN_LAUNCHCTL`, read in release today, stays as it is.
- Every PR at most 800 lines of source and config (tests and fixtures not counted); no file grows past 500 lines, and a file already past it gets new code in a new module. Each PR's last step runs `git diff --numstat origin/main...` and puts the sums in the PR body; the PR's sonnet reviewer refuses a PR past either cap, and the builder cuts it at a module boundary.
- Nothing ships to a person before the real-screen check passes: `brain screen` is hidden from help and `on` refuses while `brain_screen::READY` is false; T11's PR sets it true. README lines stay "planned" and `docs/limits.md` gets its screen bullets in T11. Guard: test: `screen_on_refuses_until_ready` (T6c).
- Made-up fixtures only. Guard: the push's public words check.

**Codebase care**
- Layering: `ARCHITECTURE.md` "Layers"; `LAYERS` in `crates/brain-repo-rules/tests/source.rs`; an unlisted crate fails `layers()`.
- Patterns: the opener `db::open(path, &Migrations, Durability)`; a store file named once in `crates/brain-index/src/files.rs`; migrations in `crates/<crate>/migrations/<namespace>/` declared as `Migrations` (`every_migration_file_is_a_declared_step`); daemon jobs by interval and `Instant` (`daemon.rs`); `brain_platform::fs::Lock` (`try_acquire`, `is_held`; `is_held` is false when the file is missing, so the tray creates it).
- Invariants:
  - Fail closed on an unreadable directory, never list, catalogue, key, tray, bus or display. Binds: T3, T6a, T6b, T7a, T8, T9, T9x, T9w.
  - Commands delete directly, in one transaction; the daemon's sample write re-reads pauses, purges and `on` inside its own transaction, so a delete or pause made mid-sample holds. Binds: T5b, T6b, T6c.
  - Only the daemon writes a segment or a stretch; a mark is a request row the daemon folds in. Binds: T6b, T6c.
  - Every path brain writes for its own binaries goes through `update::program(bin)` and `update::tray_program(bin)`. Binds: T1a, T2a.
- Registry: R9 (every way in has a way out) binds T6c, T10a; R11 binds T7a, T8, T9, T9x, T9w; R13 (no derived copy a delete misses) binds T4, T5b; R14 (no dead code) binds T5a, T6a.
- Docs: `ARCHITECTURE.md` (crates, `brain-tray`, Platforms), `docs/release.md`, `docs/limits.md` (each bullet with its pinning test, in T11), the README's privacy section and planned lines, `NOTICE`.

## Second executor

| Task | Mac session runs | Linux cloud session runs | Left to CI or a machine |
|---|---|---|---|
| T1a to T1c, T7a, T7b | `scripts/test.sh`, `sign-macos.test.sh`, the spike | none | Linux and Windows CI jobs |
| T2a, T2b, T3, T4 to T6c, T9, T9x, T9w, T10a, T10b | `scripts/test.sh` when a Mac is free | `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo nextest run --workspace` on Linux | macOS and Windows CI jobs; T2a's logon task on the Windows machine |
| T8 | none | `cargo clippy -p brain-platform --all-targets --target x86_64-pc-windows-msvc -- -D warnings` (checks `cfg(windows)` code and tests without running them; the workspace does not cross build once SQLCipher's OpenSSL is in) | every test: Windows CI and the Windows machine |

The narrower side never marks a task done: the PR's CI on all three jobs does.

## Review Focus

1. The tray dies mid-stretch: the open segment closes at the last sample. Pinned: test: `a_dead_tray_closes_the_open_segment` (T6b).
2. Two trays: the second exits. Pinned: test: `a_second_tray_exits` (T10a).
3. The key is refused after an update: capture stays off and `brain status` says why. Pinned: test: `an_unreadable_key_keeps_capture_off` (T6b).
4. A window that changes while it is read. Pinned: test: `a_window_changed_mid_read_drops_the_sample` (T6a).
5. Turning `service::SUPPORTED` and `dialog::can_ask()` on for Windows and Linux: every reader changes behaviour. Pinned: one test per reader (T2a, T2b).
6. The install moves into the bundle while doors and hooks hold the old path. Pinned: test: `a_door_registered_before_the_bundle_still_starts` (T1c).
7. A bare-binary install skips the bridge and is offered a later release first. Pinned: test: `every_release_meets_the_last_bare_binary_updater` (T1c).
8. A tray with no host must not hold the lock. Pinned: test: `no_tray_host_frees_the_lock` (T10a).

## PRs

Each row is one PR, in order; rows on one line of the order column run side by side.

| Order | PR | Est. lines | Builder | Checked on |
|---|---|---|---|---|
| 1 | T1a bundle layout and `program()` | 450 | Mac session | macOS CI |
| 2 | T1b signing and verify | 400 | Mac session | macOS CI, the Mac (spike) |
| 3 | T1c bridge release | 450 | Mac session | the Mac, a second macOS account |
| 1 | T2a login start per OS | 700 | Linux cloud | three CI jobs, the Windows machine |
| 1 | T2b the window on Windows and Linux (the sync plan's Task 9b; rebases onto 2a's `confined` list) | 500 | Linux cloud | three CI jobs |
| 1 | T3 secrets (the sync plan's Task 9) | 450 | Linux cloud | three CI jobs |
| 1 | T4 SQLCipher and the keyed opener | 250 | Linux cloud | three CI jobs |
| 1 | T6p the `Probe` trait, `FakeProbe` and the catalogue | 300 | Linux cloud | three CI jobs |
| after 4 | T5a the store | 700 | Linux cloud | three CI jobs |
| after 5a | T5b deletes, expiry, backups, canary | 450 | Linux cloud | three CI jobs |
| after 5a | T6a stretches and gates | 650 | Linux cloud | three CI jobs |
| after 6a, 3, 2a | T6b the capture job, marks, status | 700 | Linux cloud | three CI jobs |
| after 6b | T6c `brain screen` commands | 600 | Linux cloud | three CI jobs |
| after 6p | T7a macOS probe | 750 | Linux cloud (macOS CI runs its tests) | macOS CI; the Mac after 6c and 1c |
| after 7a | T7b permissions, one capturer, older history | 600 | Mac session | the Mac |
| after 6p | T8 Windows probe | 700 | Linux cloud (`cargo check -p brain-platform --target x86_64-pc-windows-msvc`) | Windows CI, the Windows machine |
| after 6p | T9 Linux base | 400 | Linux cloud | Linux CI |
| after 9 | T9x X11 probe | 350 | Linux cloud | Linux CI under Xvfb |
| after 9 | T9w Wayland probe | 450 | a second Linux cloud session | Linux CI under headless GNOME |
| 1 | T10a `brain-tray` (menu tests stub the `brain screen` runner; the login item is 2a's) | 600 | Linux cloud | three CI jobs; each machine after 6c |
| after 10a | T10b the shortcut | 300 | Linux cloud | three CI jobs, each machine |
| after 1a, 2a | T12 uninstall | 450 | Linux cloud | three CI jobs, each machine |
| after 6b, 7b | T13 hours from segments | 600 | Linux cloud | three CI jobs, the Mac |
| after 13 and PR 379 | T14 the seat check on screen-derived hours | 250 | Linux cloud | three CI jobs |
| last | T11 the real-screen check | 300 | this lane | the Mac, the Windows machine, a Linux cloud session |

A PR whose numstat passes 800 is cut before review, at a module boundary.

Parallel (walked 18 Dec, the maintainer asked for as much as cloud sessions can take): every row whose order is 1 starts at once, each its own cloud session; T7a, T8 and T9 start the hour T6p lands, T9x and T9w the hour T9 lands. A probe's Live check still waits for 6c. `TRAY_LOCK` is added by whichever of T4 and T10a merges first; the other rebases.

## Not Built

- Reading text and pixels, the model, entries: part 2. The shortcut on Wayland (spec question 4, walked 18 Dec), OCR on Linux, raw search, calls from the tray: spec Not goals.
- The menu bar spec's read guard: dropped by the spec's Container check.
- The model filling hours blocks the rules left undecided: part 2's slice 3.
- `dialog::Ask::Type`: the sync lane's, no caller here.
- Dropping the root layout from releases: not before the updater can step through a bridge release, which is not this plan.

## Live check

- T1b spike on the Mac from a signed build: the first Screen Recording grant is charged to `Brain.app` (decides the launch route); grants and the keychain item survive an update; no prompt after update or while locked; a program without a profile that claims brain's keychain group cannot read the item (a same-team program with a profile and that group can, so no other program of ours may claim it); whether `codesign --verify --strict --deep -R` applies the requirement to nested code. Owner: this lane, Sat 19 Dec, first.
- T1c: an install of the last bare-binary release updates into the bundle through the bridge release, and the last release's daemon, left running, rereads the new launch agent and layout without failing (`CODING_STANDARDS.md` older daemon). Owner: this lane, on a second macOS account.
- T7a, T8, T9x, T9w probes on real desktops (T9w: headless GNOME in the cloud session): five common apps each, what a password field reports, how each browser shows a private window; on the Mac, the front app changing is seen from the daemon (launchd, no run loop). Owners: each PR's builder.
- T2a on the Windows machine: the logon task registers as a standard user, starts with no console window, and restarts after the daemon is killed. Owner: T2a's builder.
- T10b: pressing the shortcut on each machine records a mark (CI can register the key but not press it). Owner: T10b's builder.
- T11: the spec's real-screen check on three machines. Owner: this lane, by Wed 30 Dec.

## Handoffs

- The maintainer: create the App ID `nz.omit.brain` and a Developer ID provisioning profile, add it as release secret `MACOS_PROVISION_PROFILE`, before T1b's spike. Done 18 Dec.
- End-to-end sync: T3 is its Task 9 and T2b its Task 9b, same files, backends and test names; whichever lane starts first builds it and the other consumes it. Tell the sync lane before starting either.

## Library contract

One table per crate at its pinned version, read from the crate's source: the tables at the end of this plan. Rulings taken from them: `tray-icon` with `default-features = false, features = ["ksni"]` on Linux, so no GTK or libayatana; `brain-tray` checks for a `org.kde.StatusNotifierWatcher` owner itself, since the crate reports none; `brain-tray` detects Wayland itself, since `global-hotkey` registers without error there; `IsSecureEventInputEnabled` is a raw extern in `brain-platform`; UI Automation needs the `windows` crate beside the existing `windows-sys`.

---

### Task 1a: the bundle layout and `program()`

**Files:**
- Modify: `crates/brain/src/update.rs` (`program(bin: &Path) -> PathBuf` beside `install_dir` and `exe_name`: the bundle's `Contents/MacOS/brain` when `Brain.app` is in the install, else the root binary; `tray_program(bin: &Path) -> PathBuf` the same for `brain-tray`), `crates/brain/src/runtime.rs` (the library in `Contents/Frameworks` when the binary is in a bundle), `crates/brain/src/{connect,mcp,cli,daemon}.rs` (every `install_dir(..).join(update::exe_name())` through `program`), `crates/brain-repo-rules/tests/source.rs` (new module `source/program.rs` since `source.rs` is past its cap)
- Test: `crates/brain/tests/it/update.rs`

| Test | Shows |
|---|---|
| `program_is_the_bundle_binary_when_there_is_a_bundle` | a made-up install with `Brain.app` gives the bundle path |
| `program_is_the_root_binary_without_one` | old layout unchanged |
| `tray_program_follows_program` | both layouts, `.exe` on Windows |
| `the_runtime_is_found_in_frameworks_inside_a_bundle` | `runtime::prepare` with the binary under `Contents/MacOS` |
| `every_reader_of_the_binary_path_uses_program` | source scan matching `exe_name()` in any form (qualified, split across lines) outside `update.rs`, and `current_exe()` outside `update.rs`, `runtime.rs` and `mcp.rs`'s `watch_command`; one planted fixture per form fails |

- [ ] Step 1: write the tests; run: fail.
- [ ] Step 2: implement; run `scripts/test.sh`: pass.
- [ ] Step 3: numstat in the PR body; commit `feat: brain finds its binary and runtime inside an app bundle`.

### Task 1b: signing, verify and the profile

**Files:**
- Create: `pkg/Info.plist`, `pkg/brain.entitlements`, `pkg/brain-tray.entitlements`
- Modify: `scripts/sign-macos.sh` (inside out: `Frameworks`, `brain-tray` as `nz.omit.brain.tray`, `brain`, the bundle; writes the profile's expiry date to `Contents/Resources/profile-expires`), `scripts/sign-macos.test.sh`, `crates/brain/src/update.rs` (`meets` checks the bundle), `crates/brain/src/cli.rs` status through a new module `status_profile.rs`, `.github/workflows/release.yml`, `crates/brain-repo-rules/tests/rules.rs` (`the_release_checks_what_an_update_checks`: the new strings), `docs/release.md`
- Test: `crates/brain/tests/it/update.rs`; Create `crates/brain/tests/it/status_profile.rs` with its `mod` line in `main.rs`

| Test | Shows |
|---|---|
| `a_bundle_release_verifies_the_bundle` | `meets` passes a signed made-up bundle |
| `a_bundle_signed_by_another_team_is_refused` | requirement mismatch |
| `a_bundle_with_foreign_code_inside_is_refused` | an unsigned or other-team `brain-tray` or library inside |
| `a_bundle_with_a_link_inside_is_refused` | a symlink inside `Brain.app` |
| `an_old_layout_release_still_verifies` | root binary and `lib/` |
| `a_profile_expiring_within_180_days_is_refused` (`sign-macos.test.sh`) | the sign script stops |
| `signing_is_inside_out_and_stapled` (`sign-macos.test.sh`) | order of `codesign` calls, entitlements per binary, `stapler` |
| `status_warns_30_days_before_the_profile_lapses` | reads `profile-expires`; silent at 31 days |

- [ ] Step 1 to 3 as T1a. Step 4: run the spike (Live check); keep the launch route that charged `Brain.app`, and write it into T1c before it starts.

Added 23 Dec (second read of PR 285): a root `brain-tray`, the one outside the bundle, meets the tray's code requirement too, with a test that refuses a plain file there. It must be on main before any release that carries the tray and its login item.

### Task 1c: the bridge release

**Files:**
- Modify: `scripts/build-pkg.sh`, `pkg/scripts/postinstall`, `scripts/postinstall.test.sh`, `scripts/install.sh`, `scripts/install.test.sh`, `scripts/test.sh`, `scripts/test.test.sh`, `scripts/push-wake.py`, `scripts/eval-search.py`, `scripts/eval-search.test.py` (find the runtime in the root `lib/` or in `Brain.app/Contents/Frameworks`), `.github/workflows/ci.yml` (the `pkg` job builds the bundle layout and asserts `install-dir`), `crates/brain/src/update.rs` (the move), `crates/brain-platform/src/service.rs` (the launch agent runs `program`, with `AssociatedBundleIdentifiers` if T1b's spike chose that route)
- Test: `crates/brain/tests/it/update.rs`, `crates/brain/tests/it/service.rs`

| Test | Shows |
|---|---|
| `the_bridge_release_holds_both_layouts` | root binary, root `lib/` and the bundle |
| `the_root_binary_moves_the_install_into_the_bundle_once` | `~/.local/bin/brain` and the launch agent point into the bundle; a second start changes nothing |
| `the_launch_agent_runs_program` | plist names the bundle binary |
| `every_release_meets_the_last_bare_binary_updater` | each bundle release folder has plain files `brain` and `lib/<runtime>` at its root, as 0.9's `meets` asks; the release script refuses a folder without them |
| `a_door_registered_before_the_bundle_still_starts` | an MCP door and a hook registered with the root path start after a bundle release |
| `the_root_binary_runs_as_the_bundle` | started from the root path beside a `Brain.app`, the process replaces itself with the bundle's binary, same arguments and standard streams; with no `Brain.app` beside it, it runs on |
| `the_root_copy_carries_no_restricted_entitlement` (`sign-macos.test.sh`) | `keychain-access-groups` only on the bundle's binaries |

- [ ] Step 1 to 3 as T1a. Step 4: Live check on a second macOS account.

### Task 2a: login start per OS

**Files:**
- Step 0, before code: rows in the Library contract for `schtasks` (`/create /xml` with a `LogonTrigger` for the current user, `RestartOnFailure`, no administrator; the daemon started through `conhost.exe --headless` so no console window opens; `BRAIN_HOME` passed as an argument, since a task carries no environment) and `systemctl --user` (needs the user bus; none: capture stays off and status says so), each checked on the Windows machine or a Linux cloud session. A route that fails there is replaced before code, and the row says by what.
- Modify: `crates/brain-platform/src/service.rs` becomes `service/{mod,launchd,schtasks,systemd}.rs`: `start`, `stop`, `restart_if_loaded` and the owner check per OS, for two items, `Item::Daemon` and `Item::Tray`; `SUPPORTED` true on all three; `HOW_TO_START` follows. `crates/brain/src/cli.rs` (`start`, `stop`, the update restart through `service`, not `launchctl()`), `crates/brain/tests/it/main.rs` (`confined`), `crates/brain-repo-rules/tests/rules.rs` (the variable list), `ARCHITECTURE.md` "Platforms"
- Test: `crates/brain/tests/it/service.rs`, `crates/brain/tests/it/record.rs`

| Test | Shows |
|---|---|
| `start_on_windows_registers_a_logon_task` | stub `schtasks` via `BRAIN_SCHTASKS`: create with the program and `BRAIN_HOME` |
| `start_on_linux_writes_the_user_unit` | stub `systemctl` via `BRAIN_SYSTEMCTL`: unit file written, `enable --now` |
| `stop_removes_the_item_on_each_os` | one per OS, via its stub |
| `an_update_restarts_the_daemon_on_each_os` | replaces `an_update_outside_macos_restarts_nothing_and_succeeds` |
| `an_update_restarts_the_tray` | the tray item too; on Windows the tray and daemon are stopped before the swap, since a running `.exe` blocks it |
| `each_item_restarts_after_a_crash` | the plist's `KeepAlive`, the task XML's `RestartOnFailure`, the unit's `Restart=on-failure` |
| `no_user_bus_keeps_it_off` | Linux |
| `a_scratch_home_never_replaces_the_real_item` | the owner check on each OS |
| `the_tray_item_is_a_second_item` | launchd label `nz.omit.brain.tray` running `Contents/MacOS/brain-tray`; task `brain tray`; a second user unit `brain-tray.service` with `PartOf=graphical-session.target` and `Restart=on-failure` |
| `start_outside_macos_says_so` | removed |
| one per reader: `out.rs` how-to-start line, `cli.rs` `start` and the two `runs_from` checks, `mcp.rs` the hand-over message, `record.rs` both checks | each says start, not "run brain daemon in a terminal" |

- [ ] Step 1 to 3 as T1a. Live check: register, log out and in, stop on the Windows machine.

### Task 2b: the window on Windows and Linux

The sync plan's Task 9b, taken whole if it has landed; otherwise built here to its interface, `Ask::Show` and the yes or no question only (`Ask::Type` is the sync lane's), a PowerShell window on Windows and `zenity` on Linux (stubs `BRAIN_POWERSHELL`, `BRAIN_ZENITY`, debug only), words on standard input on all three, so the macOS path stops writing them to a temporary file (`osascript_command`).

**Files:** `crates/brain-platform/src/dialog.rs` into `dialog/{mod,mac,windows,linux}.rs`; `crates/brain-platform/tests/it/dialog.rs`; `confined` and the rules list.

| Test | Shows |
|---|---|
| the sync plan's Task 9b tests, by its names | |
| `a_question_writes_no_file` | the macOS window's words reach `osascript` on standard input; no temporary file |
| `can_ask_where_a_window_can_open` | `supported()` means a window can open here: a desktop session and the tool present; replaces `assert_eq!(can_ask(), cfg!(target_os = "macos"))` |
| one per reader of `dialog::supported()` or `can_ask()`: `share.rs`, `upgrade.rs`, `hours_cmd.rs` (three), `memory_trim.rs` | each asks on a Windows or Linux desktop |
| one per reader, headless | with no display or no `zenity`, each behaves as macOS-less did; `share_outside_macos_says_so` becomes `share_with_no_window_says_so` |

- [ ] Step 1 to 3 as T1a.

### Task 3: secrets

The sync plan's Task 9, taken whole if it has landed; otherwise built here to it: `keyring-core` with `apple-native-keyring-store` (`protected`, after first unlock, this device only, no cloud sync), `windows-native-keyring-store` (`Local`), `zbus-secret-service-keyring-store`; an owner-only file backs tests only in debug builds with `BRAIN_TEST_SECRETS=1`.

**Interfaces:** `store(dirs: &Dirs, name: &str, secret: &[u8]) -> io::Result<()>`, `load(dirs: &Dirs, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>>`, `forget(dirs: &Dirs, name: &str) -> io::Result<()>`; the screen store's key is the item `screen`.

| Test | Shows |
|---|---|
| `a_secret_comes_back_and_is_forgotten`, `two_data_folders_never_share_a_secret`, `a_release_build_with_no_secret_store_refuses` | the sync plan's names |
| `a_same_user_program_reads_the_key_on_windows_and_linux` | runs the real store with the file backing off; pins the `docs/limits.md` bullet T11 adds |

**Files:** `crates/brain-platform/src/secret.rs`, `crates/brain-platform/Cargo.toml`, `.github/workflows/ci.yml` (the Linux job starts a D-Bus session and an unlocked gnome-keyring, here rather than in T9).

- [ ] Step 1 to 3 as T1a. The data protection path on macOS is T1b's Live check.

### Task 4: SQLCipher and the keyed opener

**Files:**
- Modify: `Cargo.toml` (rusqlite adds `bundled-sqlcipher-vendored-openssl`; `bundled` stays, since `ll-core` enables it, and the SQLCipher source wins in `libsqlite3-sys`'s build script), `Cargo.lock`, `crates/brain-index/src/db.rs` (`open_keyed(path, &Migrations, key: &[u8])`: a few lines that call the same private connect as `open`, `Durability::Normal` fixed, so no migration copy is ever written), new `crates/brain-index/src/db/keyed.rs` (the key as a raw 32 bytes, `PRAGMA key = "x'<64 hex>'"`, so no key derivation runs on open; the hex built in a `Zeroizing` buffer, never a plain `String`; then the check that the file reads), `crates/brain-index/src/files.rs` (`SCREEN_DIR` = `screen`, `SCREEN` = `screen/screen.db`, `TRAY_LOCK` = `tray.lock`; `brain-tray` reads the lock name from here), `.github/workflows/ci.yml` and `release.yml` (`OPENSSL_SRC_PERL` on Windows), `NOTICE` (SQLCipher, OpenSSL)
- Test: Create `crates/brain-index/tests/it/db_keyed.rs` with its `mod` line

| Test | Shows |
|---|---|
| `a_keyed_store_is_unreadable_without_its_key` | plain open fails, bytes hold no schema text |
| `a_wrong_key_is_an_error_naming_the_file` | |
| `a_keyed_store_keeps_no_migration_copy` | no copy folder after a migration |
| `plain_stores_still_open` | every existing store opens unchanged |

- [ ] Step 1 to 3 as T1a. PR body: each CI job's time before and after; over a third more, stop and ask.

### Task 5a: the store

**Files:**
- Create: `crates/brain-screen/` (`lib.rs`, `store.rs` from the port, `types.rs`, `scrub.rs` with the port's `scrub_title` and `scrub_url` only), `crates/brain-screen/migrations/screen/0001_screen.sql`: `screen_segments` (the port's columns minus `company_id`, `uid` and `device`, plus `stretch_id`, `marked`), `screen_pauses`, `screen_settings`, `screen_purges`, `screen_marks (at, tag, stretch_id)` (the stretch the mark was folded into, so a forget unmarks only what lost its mark), `never (kind CHECK (kind IN ('app','site','client','folder')), key, names TEXT, PRIMARY KEY (kind, key))` (a client row's names, domains and contacts as written, so a client renamed or removed in the directory stays gated), `sensitive_on (kind, key)` (catalogue sensitive entries the person turned on), `history_moved (source_id)`; no text, link, opt-in, client or changes tables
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
- Modify: `crates/brain-screen/src/store.rs` (or `store/forget.rs` past the cap), new `crates/brain-platform/src/fs/backup.rs` (`exclude_from_backup(dir)`: `NSURLIsExcludedFromBackupKey` on the `screen` folder once, so a WAL made later is covered; nothing elsewhere), README privacy section

| Test | Shows |
|---|---|
| `a_delete_removes_segments_and_marks_in_its_span` | in one transaction |
| `a_delete_reaches_the_bytes` | after the delete and the checkpoint, no canary title in the file or its WAL; a checkpoint a reader blocks leaves a `screen_purges` row |
| `expiry_removes_segments_after_90_days` | store level |
| `the_screen_folder_is_out_of_backups` (macOS) | the `screen` folder, not the data folder |

- [ ] Step 1 to 3 as T1a.

### Task 6p: the `Probe` trait, `FakeProbe` and the catalogue

Split out of T6a (walked 18 Dec) so the OS probes start before the store: `crates/brain-platform/src/screen/{mod,probe,catalogue}.rs` exactly as T6a's Interfaces and Modify line give them (`Frontmost`, `Privacy`, `Probe` with `password_present` and `window_id`, `FakeProbe` with `calls` and `panics`, the catalogue as data). No store, no gate. T6a then builds on it and changes no signature.

| Test | Shows |
|---|---|
| `the_fake_probe_records_every_call` | |
| `the_catalogue_turns_every_sensitive_kind_off` | one case per kind and OS |
| `no_screen_code_reads_text_or_pixels` | the Global Constraint's scan, landed here so the probes inherit it |

- [ ] Step 1 to 3 as T1a.

### Task 6a: stretches and gates

**Files:**
- Create: `crates/brain-screen/src/{stretch,gate,rules}.rs`
- Modify: `crates/brain-platform/src/screen/{mod,probe,catalogue}.rs` from the port (`walk.rs` not ported). The catalogue becomes data: one row per app with its macOS bundle id, Windows executable or app user model id, and Linux desktop id or `WM_CLASS`; every sensitive kind (password, finance, health, mail, personal chat) off by default, where the port turns off only password, finance and system; site lists by kind, not one country's; every Chromium browser marked as Chrome is

**Interfaces:**
- `Frontmost { bundle_id: String, name: String, pid: i32 }` (the port's).
- `Probe` (the port's minus `window_text` and `ocr_window`, plus `password_present(&mut self, &Frontmost) -> bool` (a password field anywhere in the window, focused or not), `window_id(&mut self, &Frontmost) -> Option<u64>` and `document(&mut self, &Frontmost) -> Option<PathBuf>` (the window's file where the OS names it, `AXDocument` on macOS, `None` elsewhere)). T6a owns the trait; T7a, T8, T9, T9x, T9w implement it and add no method.
- `Context { on: bool, paused_until: Option<i64>, tray_held: bool, other_capturer: bool }`, read by the job before any probe call: `on` and pauses from the store, `tray_held` from `Lock::is_held(files::TRAY_LOCK)`, `other_capturer` from `brain_platform::screen::other_capturer() -> bool` (false on every OS until T7b; a free function, not a `Probe` method).
- `Rules::load(store: &Store, directory: &brain_hours::Directory) -> Result<Rules, Unreadable>`; `Unreadable { what: &'static str }` names the source (`never`, `catalogue`, `directory`).
- `fn read(probe: &mut dyn Probe, ctx: &Context, rules: &Rules) -> Result<Window, Gated>` reads and gates in stages, stopping at the first gate, as the port's `read` does:

| Stage | Reads | Gates |
|---|---|---|
| 0 | nothing from the probe | `Off`, `Paused`, `NoTray`, `OtherCapturer` (from `Context`), `Unreadable` (from `Rules`) |
| 1 | `screen_locked`, `idle_secs` | `Locked`, `Idle` |
| 2 | `frontmost`, `secure_input`, `window_id` | `SecureInput`, `Never(App)`, `Sensitive` (app) |
| 3 | `window_title`, `password_present`, `privacy`, `web_area`, `document` | `Password`, `Private`, `UnknownPrivacy`, `UncataloguedWeb`, `Client` and `Folder` (by title), `Folder` (a document under a private or floored folder, or a note tagged no-ai) |
| 4 | `browser_url` (browsers only) | `NoAddress`, `Never(Site)`, `Sensitive` (site), `Client` (by domain) |
| 5 | `frontmost`, `window_id`, `password_present`, `window_title` again | `Changed` (pid, window id or title differs: a tab is not a window), `Password` (a field appeared mid-read) |

- Owed, its own PR once every probe is on main and before anything records: `document` must say "unread" apart from "none", and the gate gates on unread (a read of T6a, 23 Dec).
- `Window { app: Frontmost, window_id: Option<u64>, title: String, url: Option<String> }` exists only after stage 5; `url` is `Some` for a browser and `None` for anything else.
- `enum Gated { Off, Paused, NoTray, OtherCapturer, Unreadable, Locked, Idle, SecureInput, Never(Kind), Sensitive, Password, Private, UnknownPrivacy, UncataloguedWeb, Client, Folder, NoAddress, Changed }`.
- `Stretch { id: i64, start: i64, end: Option<i64>, marked: bool }`.

| Test | Shows |
|---|---|
| `a_gated_window_is_never_read`, one case per `Gated` variant | `FakeProbe.calls` holds only the calls of the stages up to the gating one; tick not `Failed`; moving `browser_url` into stage 3 turns the title cases red |
| `no_screen_code_reads_text_or_pixels` | as the Global Constraint |
| `a_sensitive_entry_turned_on_is_read` | `sensitive_on` row lets one through |
| `a_window_changed_mid_read_drops_the_sample` | `window_id` or `pid` differs between first and last call |
| `an_unreadable_directory_gates_every_window` | and the never list, and the catalogue |
| `a_client_is_gated_by_domain_name_or_contact_in_the_title` | made-up directory |
| `a_private_folder_in_the_title_is_gated` | |
| `a_document_under_a_floored_folder_or_tagged_no_ai_is_gated` | made-up notes folder with a `.brain-floor.toml` and a no-ai note |
| `a_password_field_anywhere_gates` | unfocused field; and one appearing between stage 3 and stage 5 |
| `sensitive_kinds_are_off_by_default_on_every_os` | mail, personal chat, health, finance, password rows on each OS's ids; a renamed client in `never` still gates |
| `a_stretch_is_one_window` | same scrubbed title, or same host in a browser |
| `a_stretch_closes_after_two_minutes_away` | |
| `a_stretch_closes_on_idle_pause_and_lock` | one case each |
| `a_stretch_closes_at_fifteen_minutes` | |

- [ ] Step 1 to 3 as T1a.

### Before Task 6b: the screen key's own form

`SystemKeys` calls `secret::store` and `load`: the login keychain on macOS and raw bytes on Linux, short of spec decision 1. Before the first caller lands, and after PR 367 so `secret.rs` is edited once, the screen item gets its own form: the data protection keychain on macOS (after first unlock, this device only), text on Linux (a wallet may keep only text), Windows as it is. A test per system. Feed and sync keys keep theirs. PR 367's `Service::Team` already has this form; call it, or add a variant of a few lines so the screen item has a service of its own.

The macOS half also waits for the signed bundle (#283, #289, #292) to be on main. The data protection keychain answers only a binary signed with the keychain access group and its provisioning profile (`secret/macos.rs`), so before then a bare `brain` could not open the screen store. PR 367 is on main.

### Task 6b: the capture job, marks and status

**Files:**
- Create: `crates/brain-screen/src/capture.rs` (from the port, metadata only), `crates/brain/src/daemon/screen.rs` (the job on its own thread, each sample bounded by a 5 s timeout; `daemon.rs` only starts it), `crates/brain/src/status_screen.rs`

| Test | Shows |
|---|---|
| `no_tray_no_capture` | lock free, no sample written |
| `a_dead_tray_closes_the_open_segment` | at the last sample |
| `capture_returns_when_the_tray_does` | R9 |
| `a_mark_lands_on_the_stretch_its_time_falls_in` | a `screen_marks` row folded in at the next sample, writing its `stretch_id` on the row (read of #421, 23 Dec: without it no forget ever unmarks); the daemon's later writes keep `marked` |
| `an_untagged_mark_is_raised_in_due_and_the_brief` | `due` and `brief.rs` carry the count and times of today's untagged marks, no title or app; a tagged mark drops out (walked 18 Dec) |
| `a_mark_in_a_gated_span_marks_nothing` | T6b marks nothing; T6c's `state` tells the tray once (moved 22 Dec for the line cap) |
| `pause_holds_inside_the_write_transaction` | a pause row written mid-sample stops that sample |
| `a_delete_mid_sample_leaves_no_row` | a forget between read and write; the write re-reads it |
| `a_stuck_probe_does_not_stop_the_daemon` | a fake that blocks; the sample is dropped at the timeout and other jobs run |
| `a_pending_purge_is_said_in_status` | |
| `the_job_expires_old_segments` | the job calls expiry daily |
| `an_unreadable_key_keeps_capture_off` | Review Focus 3 |
| `status_says_why_capture_is_off` | one case per reason: no yes, no tray, no key, no bus, no display, no idle signal, paused |

Added 23 Dec (read of T13): the job calls `Store::place_again` hourly, or the hours' second reading never runs. Test: `the_job_places_closed_segments_again`. It goes in whichever of T6b and T13 lands second.

Added 24 Dec (read of the scrub): capture does not land before the scrub follow up. The T6b PR is based on `screen-t5c-scrub-followup`, so it cannot merge before the fixes, and its body says so. Each fixed finding has a test on that branch that fails on the code before it.

Added 24 Dec (scrub follow up): a title with text glued in front of an address (anything but a space, an opening bracket or a quote) is hidden whole. The job keeps a count of titles hidden this way (`brain_screen::glued_address` says which), the number only, so it can be measured once recording runs. Test: `a_withheld_title_is_counted`.

- [ ] Step 1 to 3 as T1a.

From the reads of 5b (30 Dec), for this task: take `LONGEST_SECS` and `SAMPLE_SECS` from the store's exports, define none; keep the bump of `screen_version` on every delete when the two `forget.rs` meet, or a title read just before a forget is written just after it.

### Task 6c: `brain screen` commands

**Files:**
- Create: `crates/brain/src/screen_cmd.rs`: `on`, `off [--delete]`, `pause --for <d> | --until tomorrow`, `resume`, `forget --last <d> | --today`, `never` and `again` with `--app`, `--site`, `--client <id>`, `--folder <name>`, `--front-app`, `--front-site` (what is in front at that moment, printing nothing, so the tray never reads a window itself) (and `again` on a catalogue sensitive entry turns it on), `never --list` (the person's own never list, which is settings, not capture), `mark [--tag <word>]`, `tag --last <word>` and `tags` (the last five, for the tray), `brain tray on|off` (the tray's login item, Walked 18 Dec), `state` (on, off or paused and until when, counts only: the menu bar spec's line; a mark that fell in a gated span is reported once, moved from T6b 22 Dec); `brain_screen::READY`; the day runs 04:00 to 04:00 local as the menu bar spec
- Modify: `crates/brain/src/cli.rs` (the subcommand only)

| Test | Shows |
|---|---|
| `turning_on_asks_once_and_needs_the_tray` | stubbed dialog and service: the yes writes `on`; with the tray item turned off it starts the tray item again first |
| `the_tray_starts_with_brain` | `brain start` and an update register and start `Item::Tray` beside `Item::Daemon` once `READY` is true; `brain tray off` removes it and quits the tray; `brain tray on` and opening the app bring it back (R9) |
| `no_way_to_ask_keeps_it_off` | |
| `off_leaves_the_tray_and_off_delete_empties_the_store` | |
| `off_delete_works_with_the_key_gone` | the store is never opened: a lost key still has a way out (R9; second read of #418, 23 Dec) |
| `resume_after_pause_and_on_after_off_capture_again` | R9 |
| `again_undoes_never_for_each_kind` | R9 |
| `each_tray_menu_line_is_a_command_here` | the spec's menu, line by line |
| `never_front_app_prints_nothing` | the fake front app lands in `never`; output holds no app name |
| `a_client_id_the_directory_does_not_name_is_refused` | |
| `today_and_tomorrow_turn_at_four` | `forget --today` at 03:59 and 04:01; `pause --until tomorrow` |
| `screen_on_refuses_until_ready` | `READY` false: `on` says it is not released and writes nothing; `screen` absent from help |
| `screen_metadata_never_leaves` | a canary title, address and app name through capture; every MCP tool, every hook, and every command enumerated from the CLI's own definition, `state` included; a byte scan of the whole test `HOME` (data, temp, `Library/Logs/brain`) |
| `forget_last_and_today_reach_past_now` | `forget --last` and `--today` pass an end far past now, so a segment opened in the same second or stamped ahead by a clock since set back is taken too (reads of 5b, 30 Dec) |
| `on_is_refused_outside_the_app_bundle` | macOS: a `brain` not run from `Brain.app` refuses `on` and writes nothing, so no store is made under a key the bundle may not find later (a signed test build, 29 Dec: a root `brain` cannot read the bundle's protected keychain key). Check against the code first |

- [ ] Step 1 to 3 as T1a.

### Task 7a: the macOS probe

**Files:**
- Create: `crates/brain-platform/src/screen/mac/{front,ax,browser,input}.rs`: front app (`NSWorkspace`), title, address and password role (Accessibility), Chrome-family address by AppleScript, secure input, idle, lock; new code following the port's source, each module under 500 lines

| Test (macOS CI, behind fakes of the OS calls) | Shows |
|---|---|
| `an_ax_secure_text_field_is_password_present` | |
| `secure_input_gates` | |
| `a_chrome_family_address_comes_from_applescript` | `osascript` stubbed through `BRAIN_OSASCRIPT`, read in debug builds only |
| `a_hung_applescript_is_killed_and_gates` | a stub that never answers: killed with its process group at 2 s, the window gated `NoAddress` |
| `ax_document_is_read` | |
| `lock_and_idle_are_read` | |
| `no_accessibility_grant_keeps_capture_off` | |

- [ ] Step 1 to 3 as T1a; Live check on the Mac.

### Task 7b: permissions, one capturer and older history

**Files:**
- Create: `crates/brain-platform/src/screen/mac/permission.rs`, `crates/brain-screen/src/history.rs`

| Test | Shows |
|---|---|
| `permissions_are_asked_after_the_yes_only` | |
| `a_lapsed_screen_recording_grant_is_said_in_the_tray_and_status` | the tray's word and the status line |
| `a_second_capturer_stops_capture` | the port's source's capture running; `other_capturer()` implemented here |
| `older_history_moves_once` | a made-up source file; closed rows only; metadata only |
| `a_second_run_moves_nothing` | ids kept in `history_moved`, which no delete touches |
| `deleted_history_is_not_moved_again` | delete a moved span, `off --delete`, a second yes: nothing returns |
| `a_missing_or_unreadable_source_is_skipped_and_said` | |

- [ ] Step 1 to 3 as T1a.

### Task 8: the Windows probe

**Files:** `crates/brain-platform/src/screen/windows/{front,uia,input}.rs`

| Test (Windows CI) | Shows |
|---|---|
| `the_foreground_window_is_read` | a test window |
| `a_password_field_gates_the_window` | a test window with a password box, UI Automation `IsPassword` |
| `idle_and_lock_are_read` | |
| `an_unknown_browser_privacy_gates` | |
| `a_sample_stays_cheap_in_chromium` (Live check on the Windows machine) | a sample's UI Automation calls on a heavy Chromium or Electron window take under 100 ms at p95 and do not stall it; past that, such windows keep app and title only |

- [ ] Step 1 to 3 as T1a; Live check on the Windows machine.

### Task 9: the Linux base

Walked 18 Dec: the shared Linux pieces land first, so T9x and T9w build side by side in two cloud sessions against them and add no shared code.

**Files:**
- Create: `crates/brain-platform/src/screen/linux/{mod,atspi,logind,session}.rs`: `session::kind() -> Session { X11, Wayland, None }` from `XDG_SESSION_TYPE` and `WAYLAND_DISPLAY`/`DISPLAY`; the AT-SPI connection, focused accessible, password role, browser address and private window; logind `LockedHint` and `IdleHint` over D-Bus (Library contract rows written in Step 0); `LinuxProbe` dispatching front window and idle to a `Backend` trait with stub X11 and Wayland backends that gate everything until T9x and T9w fill them
- Modify: `.github/workflows/ci.yml` (Linux job: a D-Bus session with the AT-SPI bus, gnome-keyring, and the packages the Library contract lists; a second step running the screen tests under headless GNOME, `gnome-shell --headless --virtual-monitor 1280x800`, with Mutter's packages)

| Test | Shows |
|---|---|
| `the_session_kind_is_read` | X11, Wayland, none, one case each |
| `no_accessibility_bus_keeps_capture_off` | |
| `no_display_keeps_capture_off` | |
| `an_atspi_password_text_role_gates` | |
| `lock_is_read_from_logind` | |
| `a_browser_is_gated_until_its_privacy_is_known` | |
| `a_stub_backend_gates_every_window` | until T9x or T9w replaces it |

- [ ] Step 1 to 3 as T1a.

### Task 9x: the X11 probe

**Files:** `crates/brain-platform/src/screen/linux/x11.rs` (the X11 `Backend` only)

| Test (under Xvfb) | Shows |
|---|---|
| `the_active_x11_window_is_read` | the test sets `_NET_ACTIVE_WINDOW` and `_NET_WM_NAME` on the root window itself; no window manager runs |
| `x11_idle_is_read` | XScreenSaver |

- [ ] Step 1 to 3 as T1a.

### Task 9w: the Wayland probe

**Files:** `crates/brain-platform/src/screen/linux/wayland.rs` (the Wayland `Backend` only)

| Test (under headless GNOME) | Shows |
|---|---|
| `the_active_wayland_window_is_read` | an AT-SPI test window made active; its app and title come back |
| `wayland_idle_is_read` | `org.gnome.Mutter.IdleMonitor`; logind's hint where Mutter is absent |
| `no_idle_signal_keeps_capture_off` | |
| `the_shortcut_is_skipped_on_wayland` | `brain-tray` registers none and the menu item still marks |

- [ ] Step 1 to 3 as T1a. Live check: T11's Linux run under headless GNOME.

### Task 10a: `brain-tray`

**Files:**
- Create: `crates/brain-tray/` (binary, `main.rs`: take the lock, build the menu, run each item as a `brain screen` command), `crates/brain-platform/src/gui/tray.rs` behind feature `gui`
- Modify: `crates/brain-repo-rules/tests/source.rs` (`LAYERS`), new `source/gui.rs` (`brain_links_no_gui_crate`), `.github/workflows/ci.yml` (every job that builds the workspace gets the Linux packages), `release.yml` and `scripts/build-pkg.sh` (a separate `cargo build -p brain-tray` on three OSes, into `Brain.app/Contents/MacOS` on macOS), `scripts/install.ps1`, `scripts/windows-runtime.py` (a second binary; `install.sh` copies the folder whole and needs no change, its test checks it)

| Test | Shows |
|---|---|
| `a_second_tray_exits` | headless: the lock is taken before any GUI call |
| `the_tray_opens_no_console` | `brain-tray` is built `windows_subsystem = "windows"` |
| `quitting_the_tray_frees_the_lock` | headless |
| `each_menu_item_runs_its_command` | the spec's list, words and commands |
| `mark_with_tag_lists_the_last_five_tags` | from `brain screen tags`; empty list hides the submenu |
| `no_tray_host_frees_the_lock` | Linux: no `org.kde.StatusNotifierWatcher` owner at start, or the watcher going offline later: the tray exits, `Lock::is_held` is false, and `status_says_why_capture_is_off` names it |
| `brain_links_no_gui_crate` | as the Global Constraint |
| `the_install_carries_brain_tray` | `install.test.sh` and the Windows script |

- [ ] Step 1 to 3 as T1a.

### Task 10b: the shortcut

**Files:** `crates/brain-platform/src/gui/hotkey.rs`, `crates/brain-tray/src/main.rs`, `crates/brain-tray/icons/` (tick and cross, template and coloured)

| Test | Shows |
|---|---|
| `the_shortcut_registers` | per OS key; pressing it is a Live check |
| `a_taken_shortcut_is_said_once_and_the_menu_item_still_marks` | |
| `a_mark_flashes_a_tick_and_a_gated_mark_a_cross` | the tray swaps its icon for about a second on the command's answer and back; no dialog, no notification (walked 18 Dec) |

- [ ] Step 1 to 3 as T1a.

### Task 12: uninstall

Walked 18 Dec: one click removes brain and leaves the person's files.

**Files:** Create `crates/brain/src/uninstall.rs` (`brain uninstall`: one `dialog` yes, then `service::stop` for both items, the doors through `connect`'s existing remove path, the program files through `update::program` and `update::tray_program`, each step said and the rest still run; on Windows the running `.exe` is removed by a scheduled delete after exit); modify `crates/brain/src/cli.rs` (the subcommand only), `crates/brain-tray/src/main.rs` (the menu line), README.
**Test:** Create `crates/brain/tests/it/uninstall.rs` with its `mod` line.

| Test | Shows |
|---|---|
| `uninstall_removes_the_program_items_and_doors` | made-up install in a scratch `HOME`, stubbed service and connect: none left |
| `uninstall_leaves_notes_and_the_data_folder` | a byte-for-byte compare of the notes folder and data folder before and after |
| `uninstall_asks_once_and_a_no_changes_nothing` | |
| `a_failed_step_is_said_and_the_rest_run` | |
| `uninstall_never_touches_the_real_install_from_a_scratch_home` | the owner check, as T2a |

- [ ] Step 1 to 3 as T1a. Live check on each machine: uninstall, reinstall, the notes and screen history are there.

### Task 13: hours from segments, the bridge retires

Walked 18 Dec: the maintainer wants the port's source stopped, so hours move in part 1.

**Files:** Create `crates/brain-screen/src/hours.rs` (inside the store's door: on each closed segment, `brain_hours::classify` with the directory's rules gives an hour span or none; spans written to the hours store, never a title; a screen delete removes the unlocked hour spans in its span in the same pass); modify `crates/brain/src/daemon/screen.rs` (calls it on close), `crates/brain/src/hours_bridge.rs` (the bridge reads only while brain's own capture is off and has never been on; then it is deleted in this PR if no caller remains), README hours lines.

| Test | Shows |
|---|---|
| `a_closed_segment_becomes_an_hour_span_by_the_rules` | made-up directory, one case per rule kind |
| `an_undecided_segment_writes_no_span` | left for part 2 |
| `a_screen_delete_removes_unlocked_hour_spans_in_its_span` | a locked span stays (R13) |
| `the_bridge_stops_once_brain_capture_is_on` | no double count across the switch; the moved older history is classified once |
| `no_title_reaches_the_hours_store` | byte scan of the hours file for the canary |

Open (23 Dec, asked of the maintainer, due 29 Dec): a delete inside a reviewed week leaves the reviewed span whole, and reopening that week still counts the deleted time, because the segment is already gone and nothing rewrites the span. Build neither until answered.

- Leave it: nothing to build. The hours spec then says a delete does not reach a reviewed week, reopened or not.
- Reopening takes past deletes out: the reopen cuts the recorded `forgotten` ranges out of that week's spans (about 2 h of agent work, guess), with a test that deletes inside a reviewed week, reopens it and finds the time gone. The chief of staff leans this way: a person who deletes time expects it gone everywhere, and reviewed hours can go to a client.

Held with the same answer (second read of T13, 23 Dec): a yes to reopening a week owes no full placing, so a client added while the week was locked never claims its time there. The fix counts a change on reopen, in one transaction, with the test `a_reopened_week_is_placed_by_the_directory_of_now`; while the bridge runs, that full reading also cuts deletes out of the reopened week.

- [ ] Step 1 to 3 as T1a. Live check on the Mac: a week of hours matches the bridge's week within the blocks the rules decide, then the port's source is stopped.

### Task 14: the seat check on screen-derived hours

Added 22 Dec (chief of staff): a client's name, project and times worked out from the screen are screen content, so they get the same seat check as screen content. Needs PR 379 (the model filter's seat tiers) and Task 13. No release reaches anyone, the maintainer's Mac included, without it.

The `hours` tool gives spans whose key starts `seg:` (screen capture, the earlier capture included) only to a commercial or owner seat. It fails closed: a seat that cannot be identified gets none of them, and the reply says that hours were left out. Spans from a person's own move are unchanged.

The reply is totals, not spans (read of T13, 22 Dec), so the check filters `seg:` spans before the week's sweep: client minutes, by-source, active and unassigned minutes, unassigned stretches and accuracy.

| Test | Shows |
|---|---|
| `screen_hours_reach_commercial_and_owner_seats` | both get the screen spans |
| `screen_hours_are_left_out_for_other_seats` | consumer and unknown get none, and the reply says so |

Open: `brain hours` prints the same spans, and an AI with a shell can run it. Recommendation: the command keeps printing to a terminal and gives nothing screen-derived when its output is not one.

### Task 11: the real-screen check

**Files:** `scripts/screen-check.sh`, `scripts/screen-check.ps1`, `scripts/screen-check/` (made-up payment, password and private-window pages)

- [ ] Step 1: the script runs spec section 7's steps, each printing `reached <n>` and pass or fail, counts only; on Linux it starts Xvfb, an AT-SPI bus, a tray host and gnome-keyring first, and runs once under Xvfb and once under headless GNOME. It times a mark from the click to its `screen_marks` row (Done means 5).
- [ ] Step 2: run on the Mac, the Windows machine and a Linux cloud session through the real install path; ledger `Live check: real screen <machine>: <result>`.
- [ ] Step 2b: on the Windows machine also settle what source reading could not (PR 281's second read): `brain stop` leaves no `brain.exe` under `conhost.exe` and a stop followed at once by a start leaves it running; a daemon run update swaps `brain-current` while its own daemon runs from it; no console window flashes from the tray's commands.
- [ ] Before step 3 (read of T7a, 24 Dec): the macOS probe no longer keeps a title it should gate when two instances of one browser run, when the `AXDocument` read fails, or for any browser the catalogue does not name. Test per case, on the probe. The third is on `screen-t7a-followup` (read of T7a, 24 Dec), with its own PR before step 3. That branch covers Chromium browsers only today. Before that PR opens it also: gates a Gecko browser (a bundle with `Contents/MacOS/XUL`, Floorp for one) as a browser of unknown privacy; does the same for a WebKit browser the catalogue does not name (one whose `Info.plist` declares the `http` and `https` schemes); does not miss a Chromium framework by its name (Dia's `ArcCore.framework`); and the screen read scan also catches a bare `Command::new("Osascript")`.
- [ ] Step 3: set `brain_screen::READY` true, add the screen bullets to `docs/limits.md` with their tests, and move the README lines from planned to the release; commit `feat: screen context is released after the real-screen check on three machines`.

## Library contract tables


Read from each crate's own source at the pinned version. Source column is `crate-version/path:line`. Nothing was built or run. "Not found" says what was looked at.

Pins (newest stable on crates.io on 2026-12-18 unless noted):

| Crate | Pin | Note |
|---|---|---|
| tray-icon | 0.28.0 | disk had 0.25.1; 0.28 differs (muda 0.22, ksni backend, no libxdo) |
| muda | 0.22.3 | via tray-icon 0.28.0 |
| global-hotkey | 0.11.0 | |
| atspi | 0.30.0 | with atspi-connection 0.14.0, atspi-common 0.14.0, atspi-proxies 0.14.0 |
| x11rb | 0.14.0 | with x11rb-protocol 0.14.0 |
| keyring-core | 1.1.0 | disk had 1.0.1; apple store 1.0.3 asks for `1.1` |
| apple-native-keyring-store | 1.0.3 | 1.0.3 exists; disk had 1.0.2 |
| windows-native-keyring-store | 1.1.0 | newest |
| zbus-secret-service-keyring-store | 1.0.1 | newest |
| objc2-app-kit, objc2-application-services, objc2-core-graphics, objc2-carbon | 0.3.2 | all newest |
| windows | 0.101.0 | newest; Cargo.lock has only windows-core 0.62.2 and windows-sys 0.61.2; 0.62.2 checked too, same items |
| windows-sys | 0.61.2 (repo), newest is 0.101.0 | repo pin at `crates/brain-platform/Cargo.toml:24` |
| rusqlite | 0.41.1 (workspace), newest is 0.44.0 | 0.44 not read |
| zeroize | 1.9.2 | already in Cargo.lock |

### tray-icon 0.28.0 (with muda 0.22.3, libappindicator 0.10.0, libappindicator-sys 0.10.0, ksni 0.3.9)

| Question | Answer | Source |
|---|---|---|
| macOS: which thread | Create the tray on the main thread, with an event loop already running on it (not just created). Creating it elsewhere returns `Error::NotMainThread`. | tray-icon-0.28.0/src/lib.rs:21; src/platform_impl/macos/mod.rs:45; src/error.rs:25-26 |
| Windows: which thread | The thread that creates the tray owns a hidden window and must run a message loop. Any thread works, not only main. | tray-icon-0.28.0/README.md:12; src/lib.rs:17; src/platform_impl/windows/mod.rs:141 (CreateWindowExW on the calling thread) |
| Linux: which thread | AppIndicator backend (default): a GTK event loop must run on the creating thread. The ksni backend runs its own worker thread and needs no GTK loop. | tray-icon-0.28.0/README.md:12; src/lib.rs:17-18; src/platform_impl/ksni/mod.rs:51-53, 58-62 |
| Linux: default features | `default = ["libappindicator"]`; that pulls `dirs`, `libappindicator`, and `muda-gtk3` (so muda's `gtk3`, which pulls the `gtk` 0.19 crate). | tray-icon-0.28.0/Cargo.toml:48-57; muda-0.22.3/Cargo.toml:58-62 |
| Linux: build time | GTK 3 development files (pkg-config finds `gtk+-3.0`): Debian `libgtk-3-dev`. The appindicator library is not needed to build. | tray-icon-0.28.0/README.md:30-45; src/lib.rs:25-38; libappindicator-sys-0.10.0/src/lib.rs:13-16 (loaded at run time, not linked) |
| Linux: run time | `libayatana-appindicator3.so.1` or `libappindicator3.so.1`, tried in that order, opened with dlopen on first use. If neither opens, `libappindicator-sys` panics (does not return an error). Both names accepted, so ayatana is fine. | libappindicator-sys-0.10.0/src/lib.rs:13-52 (panic at :42 and :50) |
| libxdo via muda | Gone in this version. muda 0.22.3 has no `libxdo` feature and no xdo reference in its Cargo.toml, build.rs or src. (muda 0.20.0, which tray-icon 0.25.1 used, had it on by default: `libxdo-dev`.) | muda-0.22.3/Cargo.toml:56-70 (features are common-controls-v6, gtk3, gtk4, serde, snapshot); muda-0.20.0/README.md:26,52 |
| `ksni` feature, what it is | `ksni = ["dep:ksni", "muda-snapshot"]`: the StatusNotifierItem D-Bus backend, Linux and BSD only, ksni 0.3.x with `async-io` and `blocking`. | tray-icon-0.28.0/Cargo.toml:49-52, 107-113 |
| `ksni` feature, what it drops | With `default-features = false, features = ["ksni"]` the build drops `libappindicator`, `dirs`, GTK 3 and the dlopen of appindicator; so no `libgtk-3-dev` and no libayatana at run time. It adds zbus (async-io). If both features are on, ksni wins and cargo warns. At least one of the two must be on or the build fails. | tray-icon-0.28.0/README.md:27-28, 33-34; build.rs:1-20; src/lib.rs:127-138; src/platform_impl/mod.rs:11-30 |
| No tray host (appindicator) | Silent. `TrayIcon::new` returns `Ok`; the C library gives no signal and the icon just does not show. Nothing in the crate reports a missing host. | tray-icon-0.28.0/src/platform_impl/gtk/mod.rs:25-58 |
| No tray host (ksni) | Silent. tray-icon calls `assume_sni_available(true)`, which turns "watcher missing" and "won't show" into a callback (`Tray::watcher_offline`) instead of an error. `spawn()` errors only on a D-Bus connection failure (`Error::Dbus`) or, without that assumption, `Error::Watcher` / `Error::WontShow`. | tray-icon-0.28.0/src/platform_impl/ksni/mod.rs:51-53; ksni-0.3.9/src/blocking.rs:69-84, 116; ksni-0.3.9/src/lib.rs:373-398 |
| Detecting "no host" ourselves | Not found in tray-icon. brain would have to ask D-Bus whether `org.kde.StatusNotifierWatcher` has an owner (ksni's name for it, ksni-0.3.9/src/blocking.rs:69). | looked at: tray-icon-0.28.0/src and README.md |
| Windows with no taskbar | Window stays alive and re-registers on the `TaskbarCreated` message. No error. | tray-icon-0.28.0/src/platform_impl/windows/mod.rs:51-54, 167-174 |

### global-hotkey 0.11.0

| Question | Answer | Source |
|---|---|---|
| macOS thread | Create the manager on the main thread; an event loop must run on the main thread. Uses Carbon `RegisterEventHotKey` on the application event target. | global-hotkey-0.11.0/README.md:12; src/platform_impl/macos/mod.rs:51-76, 130-135 |
| Windows thread | Create the manager on a thread that runs a win32 message loop (need not be main); it makes a hidden window on that thread. | global-hotkey-0.11.0/README.md:11; src/platform_impl/windows/mod.rs:51-70 |
| Linux thread | No loop needed from the caller: the manager spawns its own thread that opens an X connection, polls every 50 ms. | global-hotkey-0.11.0/src/platform_impl/x11/mod.rs:32-39, 229-233, 328 |
| Key already taken, macOS | `Err(Error::AlreadyRegistered(hotkey))` when `RegisterEventHotKey` returns `eventHotKeyExistsErr`; registered with `kEventHotKeyExclusive` so another app holding it exclusively also fails. Other OS status gives `FailedToRegister`. | global-hotkey-0.11.0/src/platform_impl/macos/mod.rs:130-146; src/error.rs:17-22 |
| Key already taken, Windows | `Err(Error::AlreadyRegistered)` when `RegisterHotKey` fails with `ERROR_HOTKEY_ALREADY_REGISTERED`; any other failure is `Error::OsError`. | global-hotkey-0.11.0/src/platform_impl/windows/mod.rs:98-114 |
| Key already taken, X11 | `Err(Error::AlreadyRegistered)` when `grab_key` is refused with an X `Access` error (another client holds the grab), or when this manager already has the same key and modifiers. | global-hotkey-0.11.0/src/platform_impl/x11/mod.rs:140-185 |
| Wayland | Not supported. README says "Linux (X11 Only)". The code always opens an X connection; with no `DISPLAY` the worker thread exits and, because `new()` and `register()` ignore a dead thread, `register()` still returns `Ok(())` and the key never fires. Under XWayland the connection may succeed but grabs only see keys while an X client is focused (that last part is general X behaviour, not stated in the crate). | global-hotkey-0.11.0/README.md:7; src/platform_impl/x11/mod.rs:32-39, 43-52, 229-233 |
| What brain must do on Linux | Check `WAYLAND_DISPLAY` / `XDG_SESSION_TYPE` itself and skip the shortcut on Wayland; do not trust `Ok` from `register` there. The spec already says none on Wayland. | derived from the rows above |
| Linux deps | Pure Rust: `x11rb` 0.13.1 with feature `xkb` (a second copy beside our x11rb 0.14, as 0.13 and 0.14 do not unify) plus `xkeysym`. No system library, no `-dev` package. | global-hotkey-0.11.0/Cargo.toml:105-111 |
| Other | Features are only `serde` and `tracing`. Unsupported OSes get a no-op backend. | global-hotkey-0.11.0/Cargo.toml:45-47; src/platform_impl/mod.rs:6-30 |

### atspi 0.30.0 (atspi-connection 0.14.0, atspi-common 0.14.0, atspi-proxies 0.14.0)

| Question | Answer | Source |
|---|---|---|
| Missing accessibility bus | `AccessibilityConnection::new().await` returns `Err(AtspiError)`. Steps: session bus (`zbus::Connection::session`), then `org.a11y.Bus.GetAddress` on it, then parse and connect to that address. A failure in any step is `AtspiError::Zbus(String)` (a debug-formatted zbus error); a bad address string is also a zbus error. Not a panic. | atspi-connection-0.14.0/src/lib.rs:52-82, 103-110; atspi-common-0.14.0/src/error.rs:5, 55, 164-176 |
| Is the desktop's accessibility switch on | `atspi::connection::read_session_accessibility().await` reads `IsEnabled` on the session bus, `Err(AtspiError::Zbus)` if there is no session bus. `set_session_accessibility(true)` writes it. | atspi-connection-0.14.0/src/lib.rs:432-470 |
| Focused accessible | No "get focused" call exists in atspi (not found: looked at atspi-connection src/lib.rs, atspi-proxies src/accessible.rs, src/registry.rs, collection.rs). Two routes: (1) walk down from `connection.root_accessible_on_registry()` with `AccessibleProxy::get_children()` and `get_state()`: pick the child application's window whose `StateSet` has `State::Active`, descend to a node with `State::Focused`; (2) register for `object:state-changed:focused` and window `Activate` events with `register_event` and read `event_stream()`, caching the last focus. | atspi-connection-0.14.0/src/lib.rs:195, 316, 389; atspi-proxies-0.14.0/src/accessible.rs:78, 159; atspi-common-0.14.0/src/state.rs:31 (Active), :64 (Focused) |
| Role of an accessible, password role | `AccessibleProxy::get_role().await -> Role`; the password role is `Role::PasswordText`. Also `Role::Entry` is the plain text box. | atspi-proxies-0.14.0/src/accessible.rs:140; atspi-common-0.14.0/src/role.rs:14, 94-96 |
| Other reads | name: `AccessibleProxy::name()`; text: `TextProxy::get_text(start, end)`; interfaces: `get_interfaces()`; application: `get_application()`. | atspi-proxies-0.14.0/src/accessible.rs:40, 89, 222; src/text.rs:94 |
| Async runtime | atspi is async only. Its zbus dependency is `zbus 5.5` with feature `async-io` always on, so it works with no tokio at all (zbus runs its own executor thread); a sync `Probe` can drive it with any `block_on` (for example `async-io`'s or `futures-lite`'s). The `tokio` feature of atspi only adds `zbus/tokio`; with both on, zbus picks tokio when a tokio runtime drives the calling thread and async-io otherwise. | atspi-0.30.0/Cargo.toml:52-64, 82-86; atspi-connection-0.14.0/Cargo.toml:76-79; zbus-5.19.0/README.md:116-134 (read from the zbus on disk); atspi-0.30.0/README.md:20-33 |
| Default features | `connection`, `proxies`, `p2p`, `wrappers`. `p2p` adds peer-to-peer connections to apps (more tasks and sockets); turn off with `default-features = false, features = ["connection", "proxies", "wrappers"]` unless wanted. | atspi-0.30.0/Cargo.toml:54-64; atspi-connection-0.14.0/Cargo.toml:40-47 |
| System packages | None to build (pure Rust). To run: a session D-Bus and the AT-SPI bus launcher (Debian `at-spi2-core`). | looked at: atspi-0.30.0/Cargo.toml (no -sys crate, no build.rs) |
| In Cargo.lock | Not in the repo's Cargo.lock today (no atspi, zbus, async-io). | grep of Cargo.lock |

### x11rb 0.14.0

| Question | Answer | Source |
|---|---|---|
| Default features, system deps | No default features. `RustConnection` is pure Rust and needs no libxcb. `XCBConnection` needs `allow-unsafe-code`; do not use it. | x11rb-0.14.0/Cargo.toml (no `default` entry; features start at :41); src/lib.rs:101-103, 147 |
| Missing display at connect | `RustConnection::connect(None)` returns `Err(ConnectError)`. With `DISPLAY` unset: `ConnectError::DisplayParsingError(DisplayParsingError::DisplayNotSet)`. With a display name that cannot be reached: `ConnectError::IoError(io::Error)` (the last attempted address' error). Wayland-only sessions normally have `DISPLAY` unset, so the first case. | x11rb-0.14.0/src/rust_connection/mod.rs:112-158; x11rb-protocol-0.14.0/src/parse_display/mod.rs:51-54; src/errors.rs:82-96, 126-166 |
| Read `_NET_ACTIVE_WINDOW` | Intern the atom with `intern_atom(conn, false, b"_NET_ACTIVE_WINDOW")`, then `get_property(false, root, atom, AtomEnum::WINDOW, 0, 1)` on the root window (`conn.setup().roots[screen].root`, `screen` from `connect`); the reply's `value32()` first item is the window id (0 means none). | x11rb-0.14.0/src/protocol/xproto.rs:650 (intern_atom), :833 and :4012 (get_property); src/rust_connection/mod.rs:112 (returns screen) |
| Read `_NET_WM_NAME` | Intern `_NET_WM_NAME` and `UTF8_STRING`, `get_property(false, window, name_atom, utf8_atom, 0, len_in_4_byte_units)`; the title is the reply's `value` bytes as UTF-8. Fall back to `WM_NAME` (`AtomEnum::WM_NAME`, type `STRING`) when the property is empty. `x11rb::atom_manager!` groups the interns in one round trip. | x11rb-0.14.0/src/protocol/xproto.rs:833, 4012; src/x11_utils.rs:10-60 |
| Idle (XScreenSaver) | Cargo feature `screensaver` (`screensaver = ["x11rb-protocol/screensaver"]`; also in `all-extensions`). Call `x11rb::protocol::screensaver::query_info(&conn, root)`; reply field `ms_since_user_input`. The server may lack the extension; check with `query_extension` (xproto.rs:3089) or treat an X error as "no idle signal". | x11rb-0.14.0/Cargo.toml:56, 117; src/protocol/screensaver.rs:51; x11rb-protocol-0.14.0/src/protocol/screensaver.rs:425 |
| Class of the active window | `x11rb::properties::WmClass::get(conn, window)` gives WM_CLASS (instance, class) for an app id. | x11rb-0.14.0/src/properties.rs:99-107 |

### keyring-core 1.1.0 and the three stores

keyring-core:

| Question | Answer | Source |
|---|---|---|
| Entry points | `set_default_store(Arc<CredentialStore>)`, then `Entry::new(service, user)` or `Entry::new_with_modifiers(...)`, `set_secret(&[u8])`, `get_secret() -> Vec<u8>`, `delete_credential()`. With no default store set, `Entry::new` returns `Error::NoDefaultStore`. | keyring-core-1.1.0/src/lib.rs:65-68, 107, 209, 264, 434, 479, 556 |
| Errors | `PlatformFailure`, `NoStorageAccess`, `NoEntry`, `BadEncoding`, `TooLong`, `Invalid`, `Ambiguous`, `NoDefaultStore`, `NotSupportedByStore`. | keyring-core-1.1.0/src/error.rs:27-75 |
| Stores' keyring-core ask | apple store wants `1.1`; windows and zbus stores want `1`. One keyring-core 1.1.0 satisfies all. | apple-native-keyring-store-1.0.3/Cargo.toml:71-72; windows-native-keyring-store-1.1.0/Cargo.toml:59-60; zbus-secret-service-keyring-store-1.0.1/Cargo.toml:61-62 |

apple-native-keyring-store 1.0.3 (feature `protected`):

| Question | Answer | Source |
|---|---|---|
| Features | `keychain` (legacy login keychain) and `protected` (data protection keychain; `protected = ["security-framework/OSX_10_15"]`). No defaults; on macOS at least one is required. | apple-native-keyring-store-1.0.3/Cargo.toml:47-49; src/lib.rs:29-40 |
| Data protection route | Every call sets `use_protected_keychain()` (kSecUseDataProtectionKeychain). | src/protected.rs:244-251, 278-282 |
| Entitlement | Needs a code-signed app with a provisioning profile. Unsigned: `PlatformFailure` carrying OSStatus -34018 ("required entitlement isn't present"). | src/protected.rs:4-8, 608; README.md:15 |
| Access policy | Entry modifier `access-policy`, case-insensitive: `after-first-unlock`, `after-first-unlock-this-device-only`, `when-unlocked` (default), `when-unlocked-this-device-only`, `when-passcode-set-this-device-only`, `require-user-presence` (adds biometry/passcode on every read). Applied at write time through `SecAccessControl` with the matching protection mode. Reads while locked need `after-first-unlock...`; the default `when-unlocked` fails while locked. | src/protected.rs:99-142, 440-474, 560-595, 244-277 |
| Cloud sync | Store configuration key `cloud-sync` (`"true"` or `"false"`, default false) through `Store::new_with_configuration(&HashMap)`; `Store::new()` is local (not iCloud). `cloud-sync=true` also forbids an `access-policy` modifier (error `Invalid`). For a never-leaves-this-Mac secret use `Store::new()` and `access-policy` ending `-this-device-only`. | src/protected.rs:10-20, 381-404, 466-474 |
| Access group | Configuration key `access-group`; default is the app's own group. | src/protected.rs:394-405 |
| Other errors | -25300 is `NoEntry`; -25291 and -25292 are `NoStorageAccess`; all else `PlatformFailure`. | src/protected.rs:604-611 |
| Direct security-framework needed | Not for the above: the store already depends on `security-framework` 3.7 (optional, on with `keychain` or `protected`). Name `security-framework` directly only for options the store does not expose. | apple-native-keyring-store-1.0.3/Cargo.toml:77-79; src/protected.rs:85 |

windows-native-keyring-store 1.1.0:

| Question | Answer | Source |
|---|---|---|
| Persistence | Entry modifier `persistence` with `Session`, `Local` or `Enterprise` (case-insensitive). Default is `Enterprise`. `Local` maps to `CRED_PERSIST_LOCAL_MACHINE`, so ask for `Local` to keep the item on this machine and out of roaming profiles. Applied only when the secret is written. | windows-native-keyring-store-1.1.0/src/lib.rs:31-45; src/utils.rs:25-29, 41-52; src/store.rs:116-128 |
| Backing store | Windows Credential Manager (`CredWriteW`, generic credentials). The crate says nothing about DPAPI; it links Microsoft's `CREDENTIALW` page. Credential Manager encrypts per user; that fact is Microsoft's, not read here. | src/utils.rs:13-15, 168; src/lib.rs:35 (link) |
| Dependencies | `windows-sys` 0.61.2 (same as the repo), `zeroize` 1, feature `search` (regex) default on. | windows-native-keyring-store-1.1.0/Cargo.toml:40-42, 66-74 |
| Store lifetime | `CredentialPersistence::UntilDelete`. | src/store.rs:167-168 |

zbus-secret-service-keyring-store 1.0.1:

| Question | Answer | Source |
|---|---|---|
| Features | None of its own and no default: pick exactly one of `rt-async-io-crypto-rust`, `rt-async-io-crypto-openssl`, `rt-tokio-crypto-rust`, `rt-tokio-crypto-openssl` (also bare `crypto-*` forms). Take `rt-async-io-crypto-rust` for a pure Rust build with no OpenSSL. | zbus-secret-service-keyring-store-1.0.1/Cargo.toml:41-47; src/lib.rs:54-62 |
| Store creation with no Secret Service | `Store::new()` connects at once and returns `Err(Error::PlatformFailure(..))`. Cause: no session bus gives `secret_service::Error::Unavailable`; a bus with no provider gives a zbus error from `open_session`; both are wrapped as `PlatformFailure`. | src/store.rs:31-37, 48-60; src/service.rs:24-28; src/errors.rs:24-26; secret-service-5.2.0/src/blocking/mod.rs:43-58; src/util.rs:151-159; src/session.rs:173-181; src/error.rs:27, 43 |
| Locked collection or dismissed prompt | `Error::NoStorageAccess` (`Locked`, `NoResult`, `Prompt`). | src/errors.rs:11-17, 28-30 |
| Configuration | `new_with_configuration` accepts only an empty map, else `NotSupportedByStore`. | src/store.rs:39-46 |
| Headless | Known trouble; start gnome-keyring unlocked with a password in CI. | src/lib.rs:64-88 |

### objc2 family (macOS)

| Need | Where | Answer | Source |
|---|---|---|---|
| Frontmost app | objc2-app-kit 0.3.2, features `NSWorkspace` and `NSRunningApplication` | `NSWorkspace::sharedWorkspace().frontmostApplication() -> Option<Retained<NSRunningApplication>>`; then `bundleIdentifier()`, `localizedName()`, `processIdentifier()` (pid, -1 if none). Features pull the needed objc2-foundation features. | objc2-app-kit-0.3.2/src/generated/NSWorkspace.rs:48-50, 295-298; src/generated/NSRunningApplication.rs:134-141, 159-161; Cargo.toml:1215-1221, 1984-1996 |
| Frontmost app from a daemon | Decided 23 Dec (second read of #398): `frontmostApplication` is documented to hold until the main run loop turns, and the daemon has none. T7a takes the pid from the Accessibility system-wide element's `AXFocusedApplication`, inside an autorelease pool; no answer gates. Still owed: the live check from launchd. | not found; looked at objc2-app-kit-0.3.2/src/generated/NSWorkspace.rs |
| Accessibility trusted | objc2-application-services 0.3.2, feature `AXUIElement` (on by default) | `AXIsProcessTrusted() -> bool` (unsafe fn); `AXIsProcessTrustedWithOptions(Option<&CFDictionary>)` with `kAXTrustedCheckOptionPrompt` to show the system prompt. | objc2-application-services-0.3.2/src/generated/HIServices/AXUIElement.rs:42-66; mod.rs:118-126 |
| AXUIElement calls | same crate and feature (`AXError` feature also needed for the value call) | `AXUIElement::new_system_wide()` (AXUIElementCreateSystemWide), `new_application(pid)`, `copy_attribute_value(&CFString, NonNull<*const CFType>) -> AXError`, `AXUIElementSetMessagingTimeout`. | AXUIElement.rs:318-325, 1316-1341; mod.rs:176-204 |
| Attribute and role names | same crate | Not exported as constants. `AXAttributeConstants.rs` holds only the `AXMenuItemModifiers` bitflags and `AXRoleConstants.rs` holds nothing, because those names are C macros. Build the CFStrings ourselves: `"AXFocusedUIElement"`, `"AXRole"`, `"AXSubrole"`, `"AXValue"`, `"AXTitle"`, `"AXURL"`, `"AXSecureTextField"` (names are Apple's, not read from this source). | objc2-application-services-0.3.2/src/generated/HIServices/AXAttributeConstants.rs (one `pub` item); AXRoleConstants.rs (none) |
| Idle seconds | objc2-core-graphics 0.3.2, features `CGEventSource` and `CGEventTypes` | `CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, CGEventType)`; there is no `kCGAnyInputEventType` constant, so pass `CGEventType(!0)` (the field is a public `u32`). Per-type values (`MouseMoved`, `KeyDown`...) also exist. | objc2-core-graphics-0.3.2/src/generated/CGEventSource.rs:134-146; CGEventTypes.rs:209-228, 598-601; Cargo.toml:121-122 |
| Session lock | objc2-core-graphics 0.3.2, feature `CGSession` | `CGSessionCopyCurrentDictionary() -> Option<CFRetained<CFDictionary>>` exists; its keys (`kCGSessionOnConsoleKey`, `CGSSessionScreenIsLocked`) are not exported, so use string keys we write ourselves (names are Apple's, not read here). Notification name `kCGNotifyGUIConsoleSessionChanged` is exported. | objc2-core-graphics-0.3.2/src/generated/CGSession.rs:8-22; Cargo.toml:182 |
| Secure event input | objc2-carbon 0.3.2 | Not covered. The crate is an empty shell: `src/generated/mod.rs` holds only the `#[link(name = "Carbon", kind = "framework")]` line and no symbols. `IsSecureEventInputEnabled` (the header returns `Boolean`, an unsigned char) needs a raw `extern "C" { fn IsSecureEventInputEnabled() -> u8; }` linked to `Carbon` (or `HIToolbox`). Same for objc2-core-graphics: no match for `SecureEventInput` anywhere in these crates. | objc2-carbon-0.3.2/src/generated/mod.rs:1-21, src/lib.rs (18 lines); grep of objc2-core-graphics-0.3.2/src and objc2-app-kit-0.3.2/src |
| Workspace rule | Raw `extern` and `unsafe` here sit in `brain-platform` only, per the repo's one-crate rule for platform code. | spec section 5 |

### windows 0.101.0 and windows-sys 0.61.2

Feature names are the same in `windows` 0.62.2 (checked: `GetForegroundWindow`, `GetFocusedElement`, `CurrentIsPassword`, `UIA_IsPasswordPropertyId`, `WTSRegisterSessionNotification` all present). `windows-core` 0.62.2 is already in Cargo.lock, so pinning `windows` 0.62 would share it; 0.101 adds a second copy.

| Need | `windows` feature(s) and call | `windows-sys` 0.61 alone? | Source |
|---|---|---|---|
| Foreground window | `Win32_UI_WindowsAndMessaging` (+ `Win32_Foundation`): `GetForegroundWindow`, `GetWindowTextW`, `GetWindowThreadProcessId` | Yes, same feature names | windows-0.101.0/src/Windows/Win32/UI/WindowsAndMessaging/mod.rs:947-949, 1300, 1306; windows-sys-0.61.2/src/Windows/Win32/UI/WindowsAndMessaging/mod.rs:155, 225-226 |
| Last input time | `Win32_UI_Input_KeyboardAndMouse`: `GetLastInputInfo(*mut LASTINPUTINFO)` (`cbSize`, `dwTime`); compare against `GetTickCount` (`Win32_System_SystemInformation`) | Yes | windows-0.101.0/src/Windows/Win32/UI/Input/KeyboardAndMouse/mod.rs:103, 588-593; windows-sys-0.61.2/src/Windows/Win32/UI/Input/KeyboardAndMouse/mod.rs:20 |
| UI Automation, focused element | `Win32_UI_Accessibility` (+ `Win32_System_Com`): `CoInitializeEx`, `CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)`, `IUIAutomation::GetFocusedElement() -> IUIAutomationElement` | No. `windows-sys` has the `CUIAutomation` class id and the property id constants, but no `IUIAutomation` or `IUIAutomationElement` type or methods (no match in its Accessibility module); you would hand-write the vtables. Use `windows`. | windows-0.101.0/src/Windows/Win32/UI/Accessibility/mod.rs:921, 7304, 7344; System/Com/mod.rs:117, 338, 1747, 1835; windows-sys-0.61.2/src/Windows/Win32/UI/Accessibility/mod.rs:284 (only the GUID) |
| IsPassword | Same feature: `IUIAutomationElement::CurrentIsPassword() -> BOOL` (no extra features), or `UIA_IsPasswordPropertyId` through `GetCurrentPropertyValue`, which also needs `Win32_Foundation`, `Win32_System_Com`, `Win32_System_Ole`, `Win32_System_Variant`. Prefer `CurrentIsPassword`. | No for the method; the constant is in windows-sys (`UIA_IsPasswordPropertyId` = 30019) | windows-0.101.0/src/Windows/Win32/UI/Accessibility/mod.rs:10571, 10414-10416, 22249; windows-sys-0.61.2/.../Accessibility/mod.rs:1365 |
| Element name and process | `CurrentName() -> BSTR`, `CurrentProcessId()`, `CurrentControlType()` on `IUIAutomationElement` | No | windows-0.101.0/.../Accessibility/mod.rs:10481, 10487, 10499 |
| Session lock notification | `Win32_System_RemoteDesktop`: `WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)`; then in the window procedure `WM_WTSSESSION_CHANGE` (689, in `Win32_UI_WindowsAndMessaging`) with `wParam` `WTS_SESSION_LOCK` (7) or `WTS_SESSION_UNLOCK` (8). Needs a window on a message-pumping thread, like the tray's. Also `WTSUnRegisterSessionNotification` on exit. | Yes (`wtsapi32.dll`; constants in WindowsAndMessaging) | windows-0.101.0/src/Windows/Win32/System/RemoteDesktop/mod.rs:277-280, 10642-10643; UI/WindowsAndMessaging/mod.rs:7443, 7614-7620; windows-sys-0.61.2/src/Windows/Win32/System/RemoteDesktop/mod.rs:45; UI/WindowsAndMessaging/mod.rs:3866, 4025 |
| Verdict | Everything but UI Automation is reachable with the repo's `windows-sys` 0.61 by adding the feature names above to `crates/brain-platform/Cargo.toml:24`. UI Automation needs the `windows` crate (COM). Part 2's `Windows.Graphics.Capture` and `Windows.Media.Ocr` are also `windows`-crate (WinRT) only, features `Graphics_Capture` and `Media_Ocr`. | | windows-0.101.0/Cargo.toml (feature table); windows-sys-0.61.2/Cargo.toml:184, 235, 259, 266, 277 |

### SQLCipher through rusqlite

| Question | Answer | Source |
|---|---|---|
| Workspace version | `rusqlite = { version = "0.41", features = ["bundled", "functions"] }`, locked at 0.41.1 with libsqlite3-sys 0.39.1. Newest on crates.io is 0.44.0 (not read; do not mix this contract's feature facts with it without re-reading). | `Cargo.toml:15`; `Cargo.lock` (rusqlite 0.41.1, libsqlite3-sys 0.39.1); rusqlite-0.41.1/Cargo.toml |
| Feature chain | `bundled-sqlcipher-vendored-openssl` = `libsqlite3-sys/bundled-sqlcipher-vendored-openssl` + `bundled-sqlcipher`; `bundled-sqlcipher` = `libsqlite3-sys/bundled-sqlcipher` + `bundled`; `bundled` = `modern_sqlite`. So `bundled` is already implied and can be dropped from the list; keep `functions`. In libsqlite3-sys: `bundled-sqlcipher` = `bundled` + `sqlcipher-src`; the vendored one adds `openssl-sys/vendored`. | rusqlite-0.41.1/Cargo.toml:82-85, 90-97; libsqlite3-sys-0.39.1/Cargo.toml:43-54 |
| What gets compiled | SQLCipher 4.19.0 (SQLite 3.53.4, libtomcrypt 1.18.2 inside `sqlcipher-src` 419.0.6) from the vendored source, with `SQLITE_HAS_CODEC`; crypto from OpenSSL built by `openssl-src` 300.6.1 (OpenSSL 3.6.3). With the vendored feature the system crypto and the macOS Security framework path are not used. | libsqlite3-sys-0.39.1/build.rs:141-143, 190-196, 254-257; sqlcipher-src-419.0.6+sqlcipher-4.19.0-sqlite-3.53.4-libtomcrypt-1.18.2/src/lib.rs:11-28 |
| Non-vendored fallback | `bundled-sqlcipher` alone needs a system libcrypto (via `OPENSSL_DIR`, `OPENSSL_LIB_DIR`, `OPENSSL_INCLUDE_DIR`) and on macOS uses the Security framework; on Windows without the vendored feature it panics asking for `OPENSSL_DIR`. | libsqlite3-sys-0.39.1/build.rs:203-270; rusqlite-0.41.1/README.md:170-171 |
| Build needs, all OSes | A C compiler, `make` and `perl` (OpenSSL's Configure is a perl script; override with `OPENSSL_SRC_PERL` or `PERL`). | openssl-src-300.6.1+3.6.3/src/lib.rs:62-76, 157-160, 637-640; openssl-sys-0.9.118/Cargo.toml:44 |
| Build needs, Windows MSVC | `perl` on PATH (OpenSSL needs a full perl such as Strawberry Perl; a perl without the OpenSSL Configure modules fails), `nmake.exe` from the MSVC tools, and optionally `nasm` for the assembly routines: found on PATH it is used, else `no-asm`; `OPENSSL_RUST_USE_NASM=1` forces it, `0` forbids it. Skipping nasm costs speed only. | openssl-src-300.6.1+3.6.3/src/lib.rs:157-160, 285-290, 641-655; README.md:22-37 |
| Build needs, Linux | `perl`, `make`, a C compiler. On Debian the `perl` package suffices; Fedora needs `perl-FindBin perl-IPC-Cmd` (its error text). | openssl-sys-0.9.118/build/main.rs:338 |
| Runner images | Whether the hosted windows-2025 image has perl and nasm preinstalled is not in any source read here; check in the first CI run and, if absent, install Strawberry Perl. | not found in source |
| Licence notice | Binary distribution must reproduce notices. SQLCipher (Zetetic, BSD 3-clause): keep the copyright line "Copyright (c) 2025, ZETETIC LLC", the three conditions and the disclaimer in documentation shipped with the binary; the name may not be used to endorse. libtomcrypt inside it is public domain (or WTFPL). SQLite itself is public domain. OpenSSL 3.x is Apache-2.0: ship the licence text and any NOTICE. `sqlcipher-src` declares `MIT AND BSD-3-Clause AND blessing AND WTFPL`; `openssl-src` `MIT/Apache-2.0` (the wrapper; the OpenSSL source it carries has `LICENSE.txt`, Apache-2.0). Put all texts in `THIRD_PARTY` style notice shipped in the package and the Brain.app. | sqlcipher-src-419.0.6+sqlcipher-4.19.0-sqlite-3.53.4-libtomcrypt-1.18.2/sqlcipher/LICENSE-sqlcipher:1-22, sqlcipher/LICENSE-libtomcrypt:1-8, Cargo.toml:43; openssl-src-300.6.1+3.6.3/openssl/LICENSE.txt:1-12, Cargo.toml:117; libsqlite3-sys-0.39.1/Cargo.toml:34 |
| Key | `PRAGMA key` before any other statement. A value `x'<64 hex>'` is a raw 256 bit key and skips key derivation; any other string is a passphrase run through PBKDF2 on every open. brain uses the raw form (T4). A wrong key fails at the first read. | sqlcipher-src-419.0.6/sqlcipher/sqlcipher.c:112094-112125 (raw key parse), read by plan review 3 |

### zeroize

| Question | Answer | Source |
|---|---|---|
| Version in Cargo.lock | 1.9.2 (with `zeroize_derive` 1.5.0). Only transitive today: no `crates/*/Cargo.toml` names it, so `brain-platform` adds `zeroize = "1"` (default `alloc` gives `Zeroizing<Vec<u8>>`). windows-native-keyring-store 1.1.0 already depends on `zeroize` 1. | `Cargo.lock:4311-4317`; windows-native-keyring-store-1.1.0/Cargo.toml:73-74 |

### Findings the spec and plan should absorb

1. tray-icon 0.28.0 builds with the `ksni` backend and no GTK: `default-features = false, features = ["ksni"]` drops `libgtk-3-dev` at build and `libayatana-appindicator` at run time, and GNOME's AppIndicator extension speaks the same StatusNotifierItem protocol. The spec's "brain-tray needs GTK 3 and libayatana-appindicator" holds only for the default backend. Taken: see the Library contract rulings.
2. With the default backend, a missing appindicator library panics inside `tray-icon` on first use (libappindicator-sys 0.10.0 `lib.rs:42`), it is not an error; brain-tray should probe by trying `dlopen` of both names first, or catch the panic, to meet "no tray host: capture stays off and `brain status` says why".
3. Neither tray backend reports a missing tray host. brain-tray needs its own check (D-Bus name owner of `org.kde.StatusNotifierWatcher`).
4. global-hotkey returns `Ok` from `register` on a Linux session with no X display (its thread exits silently), so Wayland must be detected by brain.
5. `IsSecureEventInputEnabled` is not in any objc2 crate: raw extern. AX attribute and role names are not exported either: write the CFStrings.
6. apple-native-keyring-store 1.0.3 `protected` already calls the data protection keychain, so the plan's Library contract entry `security-framework` is reached through it; a direct `security-framework` dependency is not required for Task 3.
7. UI Automation needs the `windows` crate beside `windows-sys`; `windows` 0.101.0 is newest but only `windows-core` 0.62.2 is in the lock.
8. rusqlite: `bundled-sqlcipher-vendored-openssl` already implies `bundled`; replace it, keep `functions`.

### Build packages per CI job

Jobs that build the whole workspace with the `brain-tray` crate (its `gui` feature on) on Linux: the `test` job on `ubuntu-24.04` (`cargo clippy --workspace --all-targets`, `cargo nextest run --workspace`, `cargo test --doc --workspace`) and the release `build` job on `ubuntu-24.04` when it builds `brain-tray` in its own cargo run. Jobs that build only `brain` (`pkg`, release `build` for `brain`, `verify`, `upgrade`, `wasm`) need none of the GUI packages; they still need `perl` and `make` for the vendored OpenSSL (present on the stock images, not read here).

Linux apt packages, for any Linux job that compiles the `gui` feature with the default tray backend:

- `pkg-config`
- `libgtk-3-dev` (pulls glib, gdk, gdk-pixbuf, pango, cairo and atk dev files that the `gtk` crate links against)
- `perl`, `make`, `build-essential` (SQLCipher with vendored OpenSSL; normally already installed)

Linux apt packages, only for a job that runs a test or the live check that starts the tray (run time, not build time):

- `libayatana-appindicator3-1` (the default backend's dlopen target; without it the process panics)
- `xvfb` (an X display for x11rb and global-hotkey)
- `dbus-x11` or `dbus-user-session` (a session bus for atspi, zbus and the secret service)
- `at-spi2-core` (the accessibility bus launcher atspi reaches through `org.a11y.Bus`)
- `gnome-keyring` and `libsecret-1-0` (a Secret Service for the store key tests)
- a StatusNotifierWatcher plus host for the tray: not found in any crate source; choose when writing the live check

If the tray moves to `features = ["ksni"]`: drop `libgtk-3-dev` and `libayatana-appindicator3-1` from the lists above; keep the rest.

Windows jobs: no apt; need `perl` on PATH for OpenSSL and `nmake` (from the MSVC tools); `nasm` optional. macOS jobs: the Xcode tools only (`make`, `perl`, `clang` are on the image).
