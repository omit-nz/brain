# Screen context 1: capture, plan review 1

Plan: `docs/omit/plans/2026-12-18-screen-context-1-capture.md`. Spec: `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`. Repo `omit-nz/brain`, worktree `screen-context-spec`, HEAD `959091c0`. The port is `origin/menu-bar-1a-store` at `d554c302`, read with `git show`. No `.db` file was opened. Other repos are named only as "the port's source".

### Verdict

**NOT READY**

[holes: 5]

[doc: 8d144837a82b8655de6137101dbf5e77ccc73f7ef09fb2588293e14044704e5c]

Five blockers, eighteen important, five minor. The plan is built on the port as if it were a finished, liftable store plus a macOS probe. Neither holds. The port has no macOS probe, and its store and opener no longer fit main. Several of the plan's guards name tests that do not exist or have no subject. The design also places the tray, the gate list and the install layout where main's own rules or readers refuse them. Five structural holes (B1, B3, B4, B5 and the store-on-main drift in I2) is the edge of the stop rule, not past it, so no stop is raised. A revision should fix them at the design, not by patching the task text.

### Findings

#### Blockers

[finding: B1] CONFIRMED. T9 puts the GUI libraries in `brain-tray` (plan:159-167) and Library contract asks "which thread owns the loop on each OS" (plan:68). That needs `cfg(target_os)` in `brain-tray`'s source, and on Linux a `[target.'cfg(target_os = "linux")'.dependencies]` entry (the tray's GTK init). Main refuses both outside `brain-platform`: `platform_code` flags `std::os::` and any `cfg` naming the platform (`crates/brain-repo-rules/tests/source.rs:249-262`), and `platform_manifests` flags target tables (`source.rs:264-282`). The test the plan cites as the guard, `platform_code_lives_in_one_crate` (`source.rs:436`), would fail on T9. The other place, `brain-platform`, is linked by `brain`, which breaks the plan's own constraint "no `brain` dependency on a GUI library" (plan:24). The plan has no way to satisfy both. Fix: name `brain-tray` an explicit second platform crate in the scan, with a planted-fixture test that nothing else is exempt, or give the tray a loop module that `brain-platform` does not link into `brain`. Either way it is an edit to `source.rs` in T9's Files and a stated ruling.

[finding: B2] CONFIRMED. T6 "Create `crates/brain-platform/src/screen/mac/{mod,ax,browser,system,permissions}.rs`, ported from the port's source" (plan:133-135). The port holds no macOS probe. `git ls-tree -r origin/menu-bar-1a-store` shows under `crates/brain-platform/src/screen/` only `catalogue.rs`, `mod.rs`, `probe.rs` and `walk.rs`; `probe.rs` holds the `Probe` trait and `FakeProbe` only. Its own `mod.rs` header promises "the macOS probe" but none is there. T6 is therefore a from-scratch `objc2` build (accessibility reads, `NSWorkspace`, Chrome-family address by AppleScript, secure input, idle, lock, permissions). That is the largest task of the plan, sized and tested as a port. It also cannot be built or run in a Linux cloud session (see I10). Fix: say it is new code, size it against the 800-line cap (it will split into at least two PRs), and move the "port" wording to what exists: `probe.rs`, `walk.rs` and the fake.

[finding: B3] CONFIRMED. T5 test `hours_reads_the_one_gate_list` and Handoff "T5 replaces the hours filter list with the spec's section 3 list" (plan:127, 64); spec:76 "The hours spec's filter list (its section 5) becomes this list". Main has no such list in code: `grep` over `crates/brain-hours/src` and `crates/brain/src/hours*.rs` finds no password, finance, mail or gate rule. The filter is hours spec section 5 (the model stage), unbuilt. The test has no subject and passes forever. The layering is also backwards. `LAYERS` (`source.rs:9-20`) puts `brain-hours` below the plan's new `brain-screen` ("between `brain-hours` and `brain-release`", plan:7), so hours cannot read a list that `gate.rs` in `brain-screen` defines. The list would have to live in `brain-platform` (as `catalogue.rs` does) or in `brain-hours`, and `brain-screen` read it. Fix: place the list in `brain-platform::screen`, drop or rewrite the hours test against a real reader (the hours model stage, when it lands), and correct the Handoff.

[finding: B4] CONFIRMED. T1 changes the release layout (plan:72-83) and names these Files: `pkg/Info.plist`, `sign-macos.sh`, `release.yml`, `update.rs`, `service.rs`, `install.sh`, `docs/release.md`. The readers of the old layout it leaves out:
- Every door joins `update::install_dir(..).join(update::exe_name())`: `crates/brain/src/connect.rs:20` (the path Claude's MCP command and plugin run), `mcp.rs:82,137,2130`, `cli.rs:1755,1808,1822` and `daemon.rs:517`. The daemon re-executes that path after every self-update (`daemon.rs:515-520`). Once a later release drops the root copies (spec:44), each of these points at a file that is gone. During the bridge release the daemon re-executes the root `brain` and not the bundle's, so it runs outside `Brain.app`, the identity the plan buys the permissions for.
- `crates/brain/src/runtime.rs:13-18` finds the runtime library at `<exe dir>/lib/`. Spec:43 puts it in `Contents/Frameworks/`. The bundled binary then finds no library and loads no models.
- `~/.local/bin/brain` is written by `pkg/scripts/postinstall` and `scripts/install.sh` as a link to `brain-current/brain`. Spec:44 says it links into the bundle. Nothing relinks it for an install that updates through the bridge, and `scripts/build-pkg.sh` (payload is `brain-current` holding `brain`), `pkg/scripts/postinstall`, `scripts/postinstall.test.sh` and the `pkg` job in `.github/workflows/ci.yml:89-113` (it copies `target/debug/brain` into a release folder) are in no Files block.
- The launch agent: `the_launch_agent_runs_the_bundle` tests the text of a new plist, but no step rewrites an installed plist on update. `restart_if_loaded` restarts the old definition.
Fix: one `exe_path()` helper next to `install_dir` that every reader uses, with a test per reader. Add `runtime.rs`, `connect.rs`, `mcp.rs`, `cli.rs`, `daemon.rs`, `build-pkg.sh`, `postinstall`, `ci.yml` and the relink step to T1.

[finding: B5] CONFIRMED. Spec:71 and the section 3 gate "a client marked no-ai, by its domains ... name or contact" need a no-ai mark per client. T4 drops "the client tables" from the port's migration (plan:110), which are the only place the port keeps `clients.no_ai` (`0001_screen.sql`). The hours directory that replaces them has no such column: `crates/brain-hours/migrations/0001_hours.sql` has `clients(... active)`, `client_domains`, `client_contacts`, and no `no_ai`. `grep no_ai crates/brain-hours/src` finds nothing. `Rules::load(..) -> Result<Rules, Unreadable>` (plan:125) has no stated source for the never list, private folders or no-ai clients, and no task adds a no-ai column, a `brain clients mark`, or a test. The gate the spec treats as most important has no data. Fix: a task that adds `no_ai` to the hours directory (migration step, `clients` command, change count) and names it as `Rules`' source, with a test that a no-ai client's domain, name and contact each gate the window.

#### Important

[finding: I1] CONFIRMED. Global constraint "Platform code only in `brain-platform`. Guard: test: `platform_code_lives_in_brain_platform` (existing)" (plan:22). No such test exists. The existing ones are `platform_code_lives_in_one_crate` (`source.rs:436`) and `the_platform_scan_catches_os_code_elsewhere` (`source.rs:442`). A guard that names nothing that exists is a finding by the review rules. `one_connection_opener` does exist (`source.rs:326`) and is right.

[finding: I2] CONFIRMED. T4 "`open_keyed` from the port ... `Store::open` from the port" (plan:110-112) and the Container check "`hours.db`" (plan:15). Main's opener has moved on from the port's.
- The port's `open_keyed(path, migrations: &[&str], key)` (port `db.rs:27`) does not fit main's `open(path, &Migrations, Durability)` (`crates/brain-index/src/db.rs:78-93`), with `settle`, `secure_delete`, the daily copies (`drop_earlier_copies`) and `open_made`. The port's `MIGRATIONS: &[&str]` is not main's namespaced `Migrations { namespace, steps }`, and `every_migration_file_is_a_declared_step` (`source.rs:1343`) refuses an undeclared step. The port's `Store::open(dir, &Key)` needs a `Durability` ruling, and the plan gives none.
- The plan says `hours.db`; on main hours lives in `brain.db` (`crates/brain-hours/src/store.rs:55-63`, `files::BRAIN`), and `files::HOURS` is a legacy name folded away (`fold.rs:342`). `data_file_names` (`source.rs:342`) also wants the new file named once in `files.rs`.
- Copies, restore and the "made" marker for an encrypted, separately keyed file are not settled. Spec:92 "Out of backups" has no task at all.
Fix: T4 states the new opener as a change to main's `db::open` (key pragma first, then `settle`), the `Durability` for the screen store, the declared `Migrations`, the file name in `files.rs`, and the backup exclusion.

[finding: I3] CONFIRMED. Size. Source line counts of what T4 ports, from the port: `store.rs` 448, `clean.rs` 508, `never.rs` 42, plus `types.rs`, `lib.rs` and the migration, about 1,100 lines of source in one PR against the 800 cap (tests do not count). `clean.rs` is 508 as ported, over the 500 file cap before any change. T5 ports `capture.rs` 358, `walk.rs` 163, `probe.rs`, adds `stretch.rs`, `gate.rs`, a 250-line catalogue (main's `catalogue.rs` is 42 lines of host helpers, the port's is 253; the plan says "Modify" without noting the conflict), nine commands in `screen_cmd.rs` and the daemon job: also well over 800. T6 is new code (B2). Files already past the cap that a task grows: `db.rs` 668 (T4), `daemon.rs` 1685 (T5), `source.rs` 1622 against the 1500 test cap (T4, T9). `service.rs` is 207 lines and takes launchd, the bundle, Task Scheduler, systemd and XDG autostart across T1 and T2, which will cross 500 unless split per OS. The plan's guard "the repo's size check" (plan:25) is not in the repo: `.githooks/`, `scripts/` and `crates/brain-repo-rules` hold no size check. Fix: cut T4, T5 and T6 into PRs of at most 800 lines each, split `service.rs` and `clean.rs` per file, and say which tests already run.

[finding: I4] CONFIRMED. T2 flips `dialog::supported()` and `service::SUPPORTED` to true on Windows and Linux (plan:88-92) and names as readers only "the service tests and `ARCHITECTURE.md` Platforms". The other readers: `crates/brain/src/share.rs:133-134` (asserts a window exists), `crates/brain-index/src/upgrade.rs:309,333,512`, `hours_cmd.rs:49,263,335`, `memory_trim.rs:431`, `out.rs:37`, `mcp.rs:86,139-143`, `connect.rs:25`, `cli.rs:929,945`; tests `crates/brain/tests/it/share.rs:48,145`, `record.rs:19,118,546`, `connect.rs:17`, and `service.rs:610-629` (`an_update_outside_macos_restarts_nothing_and_succeeds` is a second reader of the same behaviour and is not named). Each now behaves differently on Linux and Windows (sharing "macOS only at first", the hours window, the memory-trim question). Fix: list each reader and what it does after the change, with a test per changed behaviour.

[finding: I5] CONFIRMED. `confined_isolates_external_binaries` (`crates/brain-repo-rules/tests/rules.rs:766-773`) holds that the test helper points `BRAIN_LAUNCHCTL`, `BRAIN_OPEN` and `BRAIN_AGY` at names that are not there, so no test touches the runner's own tools. T2 adds a `schtasks` stub "named by an env var" (plan:91, unnamed), and `systemd --user`, `zenity`, the desktop portal and XDG autostart are all outside the list. A test on a developer's Linux box writes a real user unit and autostart entry, or runs real `zenity`. Fix: name each variable and extend `confined` and this test.

[finding: I6] CONFIRMED. Tests that cannot fail, or whose guard cannot pass on the old code.
- T3 `a_stored_secret_loads_back`, `forget_removes_it`, `two_data_folders_do_not_share_a_secret` (plan:103) run against `BRAIN_TEST_SECRETS=1`, an owner-only file. The macOS account carrying a hash of the data folder, the data protection class and the Windows and Linux paths are never exercised. `two_data_folders_do_not_share_a_secret` passes on the file stand-in whatever the real backend does. The data protection keychain also refuses an unsigned test binary (missing entitlement), so a real macOS test needs the signed bundle: only the Live check spike covers it. The Interfaces rule asks for a test of the real implementation against a stub at the process boundary; none is named.
- T9 `brain_links_no_gui_crate` (plan:165) says "a manifest check". The repo's pattern is a scan function plus planted fixtures (`the_layer_scan_catches_an_upward_or_unlisted_dependency`, `source.rs:573`); without the fixture the check cannot be shown to fail.
- T5 has no test that part 1 never calls `window_text` or `ocr_window`, though spec:58 says part 1 "reads metadata alone". The port's `sample` calls `window_text` on every tick and stores it (`capture.rs`), so "capture from the port" carries the text read in. `FakeProbe.calls` records calls, so a test is cheap: fail when either name appears.
- T7 `a_password_field_gates_the_window` needs a password-field method on `Probe`. The port's trait has only `secure_input` (macOS), no password-focus call and no window identity (the port compares `pid` and `bundle_id` in `unchanged`). The plan never lists the trait change (see I8).

[finding: I7] CONFIRMED. Order contradictions inside the plan. T3 pins Review Focus 3 `an_unreadable_key_keeps_capture_off` (plan:41, 103) "capture stays off, `brain status` says why", but capture, `brain screen` and status wording do not exist until T4 and T5, and no task edits `brain status` at all (spec:95 requires it: no key store, no tray host, no accessibility bus). T2 `no_way_to_ask_keeps_it_off` (plan:91) tests the screen "turning on", which T5 builds. T8 `no_accessibility_bus_keeps_capture_off` and `no_display_keeps_capture_off` assert capture state the same way. Each of these needs the T5 state machine and status line; move them there and add the status task.

[finding: I8] CONFIRMED. T5 Interfaces name `Stretch { id, start, end, app, title, host, private, marked }`, `gate(&Window, &Rules) -> Result<(), Gated>` and `Rules::load -> Result<Rules, Unreadable>` (plan:125), with no definition of `Window`, `Gated`, `Unreadable`, or the `Probe` trait changes they imply. The store has nowhere to hold them: the port's migration has no `mark` column and no stretch table (`0001_screen.sql`), T4 only removes tables, and no task adds a step. `a_mark_sets_the_current_stretch` (plan:127) cannot persist, and part 2 "keeps a marked stretch" with nothing to read. Spec:54 puts "mark" in the segment row. Fix: the migration step, the `Probe` additions (password focus, window identity) and the types, in Interfaces.

[finding: I9] CONFIRMED. `## Library contract` (plan:68) defers every table to "read at execution", and lists only `tray-icon`, `global-hotkey`, `atspi`, `secret-service`, `x11rb`. Required: a table in the plan, each row with `file:line`. Left out although T1, T3, T6 and T7 wrap them: `security-framework` (data protection class, the signed-binary requirement), the `objc2` family, `windows` / `windows-sys` features (UI Automation, DPAPI, `MessageBoxW`), `zeroize`, and SQLCipher with vendored OpenSSL (does main's FTS5 and `functions` use survive the workspace switch; `secure_delete` behaviour differs). I have not run the SQLCipher build; SUSPECTED that the workspace switch needs a CI timing run on all three jobs before T4 lands (the plan has the right stop rule, plan:114).

[finding: I10] CONFIRMED. Second executor (plan:47). "T6, T7 and T8 build in a Linux cloud session against the trait" does not hold for T6 or T7. macOS `objc2` code and Windows UI Automation compile and run only on their own CI jobs; from Linux the builder gets no signal until CI, and the Live check lists them as run elsewhere. T8: the Linux CI job (`.github/workflows/ci.yml:23-72`) installs no Xvfb, no D-Bus session or `at-spi2-core`, and no GTK packages for `tray-icon`, and `.github/workflows/ci.yml` is in no task's Files. Bare Xvfb has no window manager, so `_NET_ACTIVE_WINDOW` is never set: `the_active_x11_window_is_read` (plan:155) needs the test to set the property itself (then it tests a stub) or run a WM, which the plan must say. Under `cargo nextest` each test is its own process, so each needs its own display. The plan has no line per option of the command sent to the second executor.

[finding: I11] CONFIRMED. Spec sentences with no task or test.
- "Wayland (with accessibility on)" (spec:27, table spec:84): no task or test for the AT-SPI path, or for telling Wayland from X11 (XWayland makes EWMH answer wrongly).
- "Out of backups" row (spec:92): none.
- The macOS 15 lapse the tray says (spec:90): none.
- 90 day expiry checked every hour (Container check, menu bar call): the T5 daemon job lists no expiry test; the port has `prune` but nothing calls it.
- "record a mark ... in under a second" (spec:31): no test or Live check measures it, and the mark runs through a separate `brain screen mark` process that opens the keyed store and reads the key.
- "`brain status` says why" (I7).
- Done means 6 "an install of the last bare-binary release updates into it" (spec:32): `an_old_layout_release_still_verifies` tests that the new updater accepts the old layout, not that the already-shipped updater accepts the bridge release. Only a run of the last release's own `brain update` shows it; the Live check lists no such step (plan:57), and `scripts/upgrade-check.sh` is not used.

[finding: I12] SUSPECTED. T1 "checks it with `codesign --verify --strict --deep` and the existing team requirement" (plan:81, spec:44). Main's `meets` (`update.rs:217-244`) checks each file by itself against its requirement and refuses a link. Whether `-R` with `--deep` holds nested `brain-tray` and the framework library to the team is not shown, and the listed tests (`a_bundle_release_verifies_the_bundle`) are positive only. Needed: refusals for a nested binary signed by another team, an unsigned nested library, a link in place of a file, and a bundle whose root copies differ in signer. `the_release_checks_what_an_update_checks` (`rules.rs:1296`) asserts exact strings in `sign-macos.sh` and `release.yml` and is a reader of T1's edits that the plan does not name.

[finding: I13] CONFIRMED. T9 Files (plan:161-163) names `crates/brain-tray/` and `source.rs` only, plus "release packing for the second binary on three OSes". Missing: `.github/workflows/release.yml`, `scripts/sign-macos.sh` and its test (nested `brain-tray` signed inside out), `scripts/install.sh`, `scripts/install.ps1` and `install.test.ps1`, `scripts/windows-runtime.py`, and the CI Linux packages for the GTK stack. `a_second_tray_exits` and `quitting_the_tray_frees_the_lock` (plan:165) cannot run on headless Linux CI if they start the real tray; the lock logic needs to sit apart from the loop for the test to run without a display.

[finding: I14] CONFIRMED. R14 (code nothing calls). T4 ports `clean.rs` with `scrub_text` and the scrub fixtures, T5 ports `walk.rs`, `window_text`, `ocr_window` and `AxNode`. Part 1 never stores or reads text (spec:58, Not goals); `screen_text` and `screen_links` are dropped in the same task. Their only caller is part 2. They cost 500 of the lines in I3 and a text-reading path that part 1 must then prove it never takes. Port the title and URL scrub; bring the rest with part 2.

[finding: I15] CONFIRMED. T1 depends on the maintainer making the App ID and provisioning profile and adding the release secret (spec:48 "The maintainer makes the App ID and profile"). The plan has no Handoff, gate or ordering line for it, and T1 Step 4 (spike) and T3's macOS test need it. Add it under `## Handoffs`, with who and by when.

[finding: I16] CONFIRMED. R9 (plan:34 says each of pause, off, no tray has a tested way out). Named tests drive entry only: `pause_holds_inside_the_write_transaction`, `no_tray_no_capture`. No test drives `resume` after pause, `on` after `off`, or capture returning when the tray comes back (spec:99, section 7 only on a real machine). Add each.

[finding: I17] CONFIRMED. Global constraint "No pixel, window text or OCR text in anything brain writes" has a guard (`screen_text_never_leaves`, T4) that runs against the fake probe in T4, before the capture loop and the daemon job exist (T5). It cannot reach the temp folder scan, the logs, or the crash output of the real loop. The constraint's guard should run in T5 or later too, over a run through `screen_cmd` and the daemon job. The port's one-door rule allows the opener in `brain-screen`, `screen_cmd.rs` and `screen_capture.rs`; the plan puts the job in `daemon.rs` (plan:121), so `screen_store_has_one_door` (plan:23, 113) either allows `daemon.rs` or the job moves to its own module. Say which.

[finding: I18] CONFIRMED. A change "safe while the last released daemon still runs" (`CODING_STANDARDS.md:5`): the new launch agent definition, the bundle layout and the keyed store each give an older daemon something to reread or restart. No task says what the released 0.9 daemon does with the new plist and layout, by a test or a recorded run. The "derived copy" rule (`CODING_STANDARDS.md:6`) also applies to T6's `older_history_moves_once`, which writes a copy of another program's history: what happens when the source is edited, removed, returned or moved is not stated.

#### Minor

[finding: M1] CONFIRMED. Plan:30 cites `dialog::ask` at `crates/brain-platform/src/dialog.rs:32-48`. Those lines are `Ask`, `Answer` and `supported`; `ask` is at `dialog.rs:67`. The other cites hold: `LAYERS` at `source.rs:9-20`, `db.rs:78` `open`, `daemon.rs:51-73` the interval constants, `fs.rs:514-516` the `Lock` struct (its `is_held` at `fs.rs:550` is what a daemon probe would use), spec's `Cargo.toml:15`, `source.rs:317-323`, `dialog.rs:47-49`, `service.rs:13`.

[finding: M2] CONFIRMED. Docs that move (plan:36) lists `docs/limits.md`, but every entry there is "tied by name to the test that pins it" (`docs/limits.md:3`); the plan names no test for the key-on-Windows-and-Linux, paging or Wayland lines.

[finding: M3] CONFIRMED. T9 `each_item_runs_its_brain_screen_command` says "menu items and their words as spec section 5", but spec:100 defers the words to the menu bar spec's "The menu bar item", which sits on another branch (`origin/worktree-brain-menu-bar-spec`) and the port, not on main. A reader of this repo cannot find the words. Quote the list in the spec.

[finding: M4] CONFIRMED. Command names in T5 (`forget`, `never`, `again`, `mark`) do not map one to one onto the three deletes ("last 15 minutes", "last hour", "today") the tray offers (spec:100, spec:106). Say which command and flags the deletes use.

[finding: M5] CONFIRMED. T6 `older_history_moves_once` cites "menu bar calls 1 and 4". Call 4 (copy a client list) overlaps the client directory the hours work already has (`crates/brain/src/clients_cmd.rs:14,49,79` reads an old no-ai list). Say whether T6 moves history only, and where the client copy lives; see B5.

### Claims Checked

| Claim | Result |
|---|---|
| `LAYERS` at `source.rs:9-20`; new `brain-screen` between `brain-hours` and `brain-release` | Cite holds. The placement makes hours unable to read `brain-screen` (B3). `brain-tray` is not in `LAYERS`; T9 adds it. |
| `platform_code_lives_in_brain_platform` exists | False; real name `platform_code_lives_in_one_crate` (I1). |
| `one_connection_opener` exists and holds `open_keyed` in `db.rs` | True (`source.rs:326`, text match on `Connection::open`). |
| `db.rs:78` is the one opener; port's `open_keyed` lifts in | Cite holds; the lift does not (I2). |
| `Cargo.toml:15` rusqlite `bundled` | True (`features = ["bundled", "functions"]`). |
| `fs::Lock` at `fs.rs:514-516`, freed when its process dies | True (`flock` / `LockFileEx`); `try_acquire` and `is_held` serve both the tray and the daemon's check. |
| `dialog::ask` at `dialog.rs:32-48` | False cite (M1); `supported()` is macOS-only at `:47-50` as the spec says. `BRAIN_TEST_DIALOG` stand-in exists. |
| `service.rs:13` macOS-only | True. Many readers flip with it (I4). |
| Update layout at `update.rs:217-235` | Holds (`meets`, `update.rs:217-244`). Readers of the layout elsewhere are missed (B4). |
| Daemon jobs by interval and `Instant` (`daemon.rs:51-73`) | Holds as constants; the daemon is 1685 lines (I3). |
| `start_outside_macos_says_so` readers are the service tests and ARCHITECTURE | Incomplete; also `an_update_outside_macos_restarts_nothing_and_succeeds` (`tests/it/service.rs:621`) and the readers in I4. |
| The port brings a macOS probe | False (B2). |
| Port's `open_keyed`, `Store`, `MIGRATIONS` drop into main | False (I2). |
| `hours.db` | Stale; hours is in `brain.db` (`store.rs:55-63`). |
| Hours has a filter list T5 replaces | False (B3). |
| Client tables dropped safely | No: the no-ai column goes with them and the directory has none (B5). |
| `scripts/sign-macos.test.sh`, `install.test.sh`, `release.yml` exist | True. `pkg/scripts/postinstall`, `build-pkg.sh`, `postinstall.test.sh` also exist and are missed (B4). |
| `docs/omit/reviews/2026-12-18-screen-context-spec-review-1.md` exists | True. |
| Dates: Sat 19 Dec, Wed 30 Dec 2026 | Both are those weekdays. |
| Plan and spec hold no en dash, em dash or emoji | True (checked by script). No private names found in either. |
| Spec Vision section present | True (spec:13-19). |
| Spec section 3 gates each have a named assertion | Partly: one test `a_gated_window_is_never_read` "one case per gate"; no-ai and folder gates have no data (B5). |
| Container check present in the plan | Present, cites the spec's; it keeps `hours.db` (stale) and the port's store. No new cache or IPC layer. Not a blocker on the check itself. |
| Library contract tables with `file:line` | Absent; deferred (I9). |
| Live check section with last task | Present; lacks the bridge update from the last release (I11). |
| Handoffs | Two present; the App ID and profile is missing (I15). |

### Commands Run

- `pwd && git log --oneline -3`: worktree path correct, HEAD `959091c0`.
- `git show origin/menu-bar-1a-store:<path>` for `capture.rs`, `lib.rs`, `types.rs`, `0001_screen.sql`, `store.rs`, `db.rs`, `probe.rs`, `mod.rs`, `Cargo.toml`, `clippy.toml`; `git ls-tree -r origin/menu-bar-1a-store` (screen files only). Line counts: `store.rs` 448, `clean.rs` 508, `capture.rs` 358, `walk.rs` 163, `catalogue.rs` 253, `never.rs` 42.
- `grep` and `sed` over `crates/` for `SUPPORTED`, `can_ask`, `install_dir`, `exe_name`, `current_exe`, `no_ai`, `Connection::open`, migration declarations, `BRAIN_LAUNCHCTL`.
- `wc -l` on `db.rs` 668, `daemon.rs` 1685, `service.rs` 207, `source.rs` 1622, `update.rs` 413, `dialog.rs` 133.
- A Python scan of the plan and spec for dashes and emoji: none.
- `shasum -a 256` of the plan: `8d144837...4e5c`.
- Not run: `cargo test`, `cargo nextest`, `cargo build` with SQLCipher. A build and a timing run were not within a read-only review.

### Deferred Contradictions

- **The gate list's home.** T5 defines it in `brain-screen` (`gate.rs`); the hours Handoff and `hours_reads_the_one_gate_list` need hours to read it from below. Collides T5 with the hours lane (B3).
- **Whose data holds no-ai marks.** T4 deletes the port's client tables; T5's `Rules::load` reads them from nowhere named. Collides T4 and T5 (B5).
- **Probe trait.** T5 owns the trait the port gave; T6, T7 and T8 each need methods it lacks (password focus, window identity, Wayland). Whoever adds them first decides the others' shape; nothing settles it (I8).
- **Launch route.** T1's spike decides it, and T6 and T3 (macOS) depend on the answer; T1 Step 4 says "keep that one" without saying how T6 then reads it.
- **`Durability` and backups for the screen store.** T4 chooses, T6's history move and T5's expiry both depend on it (I2, I11).

### Not Checked

- Whether `bundled-sqlcipher-vendored-openssl` keeps FTS5 and the `functions` feature the whole workspace uses, and its CI time on three jobs. Settled by a build on each OS before T4.
- Whether `codesign --verify --strict --deep -R=<requirement>` applies the requirement to nested code (I12). Settled by a signed fixture bundle on a Mac.
- Whether GitHub's `windows-2025` runner gives UI Automation a desktop for T7's test window, and whether `ubuntu-24.04` carries the GTK packages `tray-icon` needs. Settled by one CI run.
- Whether the data protection keychain works from an unsigned test binary (believed not; T1's spike).
- The menu bar spec's menu words, which live on a branch outside main (M3).
- Part 2's spec, which this plan's `Stretch` and mark feed; I did not read it.
