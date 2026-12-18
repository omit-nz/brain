# Screen context 1: capture, plan review 2

Plan: `docs/omit/plans/2026-12-18-screen-context-1-capture.md`. Spec: `docs/omit/specs/2026-12-18-screen-context-1-capture-design.md`. Earlier report: `docs/omit/reviews/2026-12-18-screen-context-1-plan-review-1.md` ("review 1"). Repo `omit-nz/brain`, worktree `screen-context-spec`, HEAD `aabffd73`. The port is `origin/menu-bar-1a-store` at `d554c302`, read with `git show`; the sync plan is `origin/docs/b2-e2ee-sync-plan`, Tasks 9 and 9b. No `.db` file was opened. Other repos are named only as "the port's source".

### Verdict

**NOT READY**

[holes: 3]

[doc: 4b540346d162fc82cc86569bc7b238d35a52ad52a690ba04f6f0cc17f59c7582]

One blocker, thirteen important, six minor. The plan is a real rewrite: it closes most of review 1's blockers (the tray's platform code, the gate list's home, the no macOS probe, the missing App ID handoff). What is left is mostly places where the plan names a mechanism that cannot do its job: a source scan that matches nothing on main, a "fake panics" test whose panic the port's loop catches, a `cargo metadata` check that cannot tell one crate from another, a `SUPPORTED` flip that leaves `stop` and update restarts calling `launchctl` on Linux. The three structural holes: nothing starts `brain-tray` on macOS or Windows (B1), the install move leaves every registered door and hook on the old path (I1), and the keyed store's opener, durability and copies are undecided (I4). Three is under the stop line.

### Review 1, finding by finding

| Review 1 | Closed by this plan? |
|---|---|
| B1 tray needs platform cfg in `brain-tray` | Closed in design: tray and shortcut live in `brain-platform` behind `gui`; `brain-tray` has no platform code. Residual test problem: I12. |
| B2 the port has no macOS probe | Closed: T7 says "new code following the port's source". Its size is still open (I5). |
| B3 gate list home, `hours_reads_the_one_gate_list` | Closed: both gone; spec:76 says part 2 reads this list. |
| B4 readers of the old layout | Partly. `program()` added and `connect.rs`, `mcp.rs`, `cli.rs`, `daemon.rs`, `runtime.rs`, `build-pkg.sh`, `postinstall` named. Still open: the new scan cannot fail (I2), registered doors and hooks (I1), `scripts/test.sh`, `scripts/push-wake.py`, the `pkg` job in `ci.yml` (I2). |
| B5 no-ai data has no home | Partly. Now a `client` kind in `never` plus `Rules::load(store, directory)`. The port's `never.rs` is a JSON file of apps and sites, its `never` table has kinds `profile`, `company`, `person`, and no command writes a client or a private folder (I9). |
| I1 guard names a test that does not exist | Closed: `platform_code_lives_in_one_crate` is at `source.rs:436`. |
| I2 opener, `hours.db`, durability, backups | Partly. `hours.db` gone; the opener, `Durability`, copies, file name and backup exclusion are still not decided (I4). |
| I3 PR and file size | Open (I5). |
| I4 readers of `SUPPORTED` and `dialog::supported` | Partly: five files named; `out.rs`, `cli.rs`, `record.rs`, `brain-platform/tests/it/dialog.rs:79` missing, and `stop` and restart not covered (I6). |
| I5 `confined` | Partly: `schtasks`, `systemctl`, `zenity` added; PowerShell, the `security` tool, the autostart folder not (I6). |
| I6 tests that cannot fail | Partly closed: T3 now runs real stores; `brain_links_no_gui_crate` has a planted manifest; `part_one_never_reads_text` added. New problems: I3, I12. |
| I7 order contradictions | Partly: a status task exists in T6. Still: Review Focus 3 test is in no task; T2 tests a state T6 builds (I8). |
| I8 interfaces undefined | Mostly closed: migration columns and `Window` given. `Gated`, `Unreadable`, `Frontmost` and the `Probe` additions are still not listed (I10). |
| I9 Library contract | Open (I11). |
| I10 second executor | Partly: T7 to Mac, T8 to Windows, CI packages in T9. No line per option, no window manager under Xvfb (I11). |
| I11 spec sentences without tests | Partly: backups, lapse, status, bridge live check added. Still open: Wayland, expiry from the job, the shortcut, stretch closing on idle, pause and lock (I9). |
| I12 `codesign --deep -R` | Partly: `a_bundle_signed_by_another_team_is_refused`. No nested `brain-tray` or unsigned nested library case (I9). |
| I13 T9 release files | Partly: `release.yml` and `build-pkg.sh` added; `install.sh`, `install.ps1`, `windows-runtime.py` not. |
| I14 R14 dead text code | Open: T5 still ports `clean.rs` (508 lines) and the text scrub fixtures, T6 ports `walk.rs` (I5). |
| I15 App ID handoff | Closed (plan:65). |
| I16 R9 exits | Open: no `resume` after `pause`, `on` after `off`, or capture back after the tray returns, except T11 on real machines (I9). |
| I17 canary and one door | Open (I9, M2). |
| I18 older daemon, derived copy | Open: no test or ruling for the plist and layout an older daemon rereads, nor for what `older_history_moves_once` does when its source changes (I9). |
| M1 cite | Closed. |
| M2 limits.md pins | Open (I9). |
| M3 menu words | Open (M4). |
| M4 delete commands | Open (M4). |
| M5 call 4 and the client directory | Open (I9). |

### Findings

#### Blockers

[finding: B1] CONFIRMED. Nothing starts `brain-tray` on macOS or Windows, and the plan's flow needs it running. The daemon captures "only while `brain-tray` holds its lock" (plan:20-21, spec:30, spec:100). Spec:91 gives login start for the tray on Linux only (XDG autostart); on macOS the launch agent and Windows the logon task run the daemon (plan:93: `start_on_windows_registers_a_logon_task`). The bundle's launch route (spec:45) is about the daemon too. No task says what `brain screen on` does when the tray is not running, and T11's first step is "turn on, segments rise" (spec:113). As written, a Mac or Windows person says yes, the lock is not held, and capture stays off with `brain status` saying "no tray", which is a command-line fix for a one-yes feature (Vision 3). Fix: decide the starter per OS (launch agent entry for the tray, a second logon task, or `screen on` spawning it detached), add it to T2 and T10, and add `turning_on_starts_the_tray` and `a_tray_not_running_is_said_and_started_by_on` to T6.

#### Important

[finding: I1] CONFIRMED. T1 moves the install into the bundle and spec:44 has "a later release drops the root copies", but every registered door and hook holds the old literal path. `connect::installed` returns `install_dir(..).join(exe_name())` (`crates/brain/src/connect.rs:20`) and `claude_code` and `codex` hand that string to `claude mcp add` and `codex mcp add` (`connect.rs:44`, `:60`); `plugin/hooks.json:5-17` is `'{{brain}}' hook ...`, filled with the same path. `mcp::hand_over` exits 1 when `install.join(exe_name())` is not a file (`mcp.rs:82-88`). `the_root_binary_moves_the_install_into_the_bundle_once` (plan:81) relinks `~/.local/bin/brain` and the launch agent only. When the root copy goes, each registered door and hook fails (hooks silently, through `|| true`). `program()` only fixes the paths written from now on. Fix: the bridge release re-runs the connect step for every connected tool (or leaves a root link to the bundle binary), with a test that a registered door still starts after the root copy is removed.

[finding: I2] CONFIRMED. `every_reader_of_the_binary_path_uses_program` (plan:81) "a source scan for `join(exe_name())` outside `service.rs`" matches nothing on main. Every reader writes `join(update::exe_name())` (`connect.rs:20`, `mcp.rs:82`, `:2130`, `cli.rs:1755`, `:1808`, `:1822`, `daemon.rs:517`), and `mcp.rs:136-137` splits the call across two lines. `update.rs:222` is `PathBuf::from(exe_name())`. The test is green on the old code. It also cannot see `std::env::current_exe()` readers: `runtime.rs:13`, `mcp.rs:2105` (`watch_command` bakes the path into a command). The readers outside Rust that T1 does not name: `scripts/test.sh:7` (reads `brain-current/lib/libonnxruntime.dylib`, which spec:43 moves), `scripts/push-wake.py:70` (`brain-current/brain`), `.github/workflows/ci.yml:99-110` (the `pkg` job builds a root-layout release folder and asserts `install-dir`), `scripts/postinstall.test.sh`, `scripts/install.test.sh`. Fix: the scan matches `exe_name()` and `current_exe()` with a planted fixture per form, and the missing files go into T1's Files block. Note main has moved since the spec (`origin/main` is `d7186f09`, 3,345 lines on): these readers are now at `connect.rs:221`, `mcp.rs:88,146,2147`, `cli.rs:1850,1903,1917`, so every cite in plan:78 is stale.

[finding: I3] CONFIRMED. The "fake probe panics" guards cannot fail as worded. `part_one_never_reads_text` (plan:20, 137) and `a_gated_window_is_never_read` rely on the fake panicking when `window_text` or `ocr_window` is called. The port's loop wraps every sample in `catch_unwind` (port `crates/brain-screen/src/capture.rs:12,128-131`) and returns `Tick::Failed`, so a panic from a forbidden call is swallowed. The port's `FakeProbe.panics` is "the next call by this name panics, once" (port `probe.rs`, `panics: RefCell<Option<&'static str>>`), one name, one shot. A test that asserts only "no panic escaped" passes while the code reads text. Fix: assert `FakeProbe.calls` holds neither name over the run and the tick is not `Failed`; mutate a `window_text` call into the loop and watch it go red.

[finding: I4] CONFIRMED (the keyed `VACUUM INTO` point SUSPECTED). T4 gives the keyed opener one sentence (plan:112) and leaves what main's opener forces open.
- `db::open(path, &Migrations, Durability)` has about 25 callers (`upgrade.rs:125,145,252`, `store.rs:270,285`, `lib.rs:106`, `sessions.rs:426,936`, `activity.rs:144`, `copies.rs:204`, and others); "a `key: Option<&[u8]>` reaching `open`" changes them all, and none is in T4's Files. A second opener in a new module may not call `Connection::open`: `one_connection_opener` (`source.rs:317-326`) allows `db.rs` alone.
- `Durability::Full` keeps a migration copy (`db.rs:113`, `keep_copy` `:412`, `vacuum_into` `:424-433`), so a later screen migration would copy segments into a file the person's delete never touches (R13); whether a keyed `VACUUM INTO` writes an encrypted copy is not shown. The plan names no `Durability`.
- The file name belongs once in `crates/brain-index/src/files.rs` (`source.rs:338-352`), the steps in a namespaced `crates/<crate>/migrations/<namespace>/` declared as `Migrations` (`every_migration_file_is_a_declared_step`, `source.rs:1343`); plan:121 says "migration `NNNN_screen` (the next free number)", which reads as one shared sequence. Neither `files.rs` nor a namespace is in a Files block.
- The port's commits show two files this needs that T4 omits: `.github/workflows/ci.yml` and `release.yml` (port `8db21374`: Windows needs `OPENSSL_SRC_PERL=C:/Strawberry/perl/bin/perl.exe` for the vendored OpenSSL, or the Windows build fails) and `NOTICE` (port `e2336519`). `ll-core` enables `rusqlite/bundled` itself (`ll-core-0.2.3/Cargo.toml:78-83`), so the workspace line cannot drop `bundled`; both features are on, and `libsqlite3-sys` 0.39.1's `build.rs:141` takes the SQLCipher source when `bundled-sqlcipher` is on. That works, but say it.
- `exclude_from_backup` is not on main; the port's is `tmutil addexclusion` in a 1,004-line `fs.rs` (main `fs.rs` is 1,004 lines too), while spec:92 says `NSURLIsExcludedFromBackupKey`. T5 has the test (`the_store_folder_is_out_of_backups`) and no file for the code, and excluding "the store folder" must not mean the data folder.
Fix: T4 states the signature change and its callers, `Durability::Normal` for the screen file with no copies (or the copy is shown encrypted), the `files.rs` constant, the namespace, the CI and `NOTICE` edits, and T5 names the new module that holds the backup exclusion.

[finding: I5] CONFIRMED. Tasks exceed the 800 line PR cap and 500 line file cap (plan:27), and the plan does not say which tasks are PRs. From the port: `store.rs` 448, `clean.rs` 508, `types.rs` 70, `never.rs` 42, `capture.rs` 358, `walk.rs` 163, `probe.rs` 111, `catalogue.rs` 253. T5 ports about 1,070 lines before its migration, stretch columns, expiry and client kind; T6 ports about 880 and adds `stretch.rs`, `gate.rs`, nine commands in `screen_cmd.rs`, the daemon job and the status line; T7 is a from-scratch `objc2` probe (front app, Accessibility, AppleScript, secure input, idle, lock, permissions); T1 is signing, verify, bridge, relink, profile and nine readers. Also:
- T5 and T6 still port text code part 1 never calls: `clean.rs` `scrub_text` and its four fixtures, `walk.rs`, `window_text`, `ocr_window` (spec:58 "part 1 reads metadata alone"). That is R14 for 500+ lines, and it feeds I3. Port `scrub_title` and `scrub_url`; part 2 brings the rest.
- Files already past their caps that the plan grows: `source.rs` 1,622 (test cap 1,500; T5, T10), `rules.rs` 2,594 (T2), `cli.rs` 2,545 (T6 status), `daemon.rs` 1,685 (T6 job), `db.rs` 668 (T4), `fs.rs` 1,004 (backup exclusion). Say which new module each goes into.
Fix: cut T1, T5, T6, T7 into PRs of at most 800 lines each (for example T5 into migration and store, then stretch columns and expiry), and give each a numstat check in its Steps.

[finding: I6] CONFIRMED. T2 flips `service::SUPPORTED` and `dialog::supported()` on Windows and Linux and builds `start` only.
- `Launchctl::stop` (`service.rs:148-157`), `restart_if_loaded` (`:160-172`), `check_owner` (`:100-125`, reads `Library/LaunchAgents/...` and `HOME_KEY`) and `domain()` (`:200`, `unsupported().map(|()| String::new())`, which is `Ok` once `SUPPORTED` is true) are launchd-shaped. After the flip `brain stop` (`cli.rs:819`) runs `launchctl bootout` on Linux and fails with a missing program; `brain update` (`cli.rs:1830`) reports nothing restarted while systemd keeps the old daemon. `check_owner` exists because launchd, like a Task Scheduler task or a user unit, knows one name per person: a scratch `BRAIN_HOME` brain would replace the real logon task. T2 has no stop, restart or owner test.
- Readers of `SUPPORTED`, `can_ask` or `supported()` that change behaviour and are not in T2's Test list: `out.rs:37`, `cli.rs:929,945,1752`, `connect.rs:25`, `mcp.rs:139-143` (named by file only), `tests/it/record.rs:19,118`, and `crates/brain-platform/tests/it/dialog.rs:79` (`assert_eq!(can_ask(), cfg!(target_os = "macos"))`, which breaks). `an_update_outside_macos_restarts_nothing_and_succeeds` (`tests/it/service.rs:610-629`) is a second reader of the same behaviour.
- `confined` (`crates/brain/tests/it/main.rs:69-84`) isolates `BRAIN_LAUNCHCTL`, `BRAIN_OPEN`, `BRAIN_AGY`. The plan extends it for `schtasks`, `systemctl`, `zenity` (plan:26) but names only two variables, and omits the PowerShell window that sync Task 9b adds, the `security` tool on macOS, and the XDG autostart folder. `BRAIN_LAUNCHCTL` is read in release builds (`cli.rs:1740`); adding two more release-readable stubs for a command that registers a program to run at login is a choice the plan should rule on (the port reads its own test switches only through `debug_env`).
Fix: T2 covers stop, restart and owner on each OS with a test per verb and per reader, and names every variable.

[finding: I7] SUSPECTED. The mark crosses two processes and the plan does not say how. The stretch lives in the daemon's capture job; `brain screen mark` is a separate process (plan:131, "acts only through `brain screen` commands", spec:100). To set "the current stretch's mark" the command must find the open stretch in the store and know whether the current window is gated; the daemon, still holding its own `Stretch { marked }`, then writes the next sample with `marked` false. `a_mark_sets_the_current_stretch_within_a_second` and `a_mark_on_a_gated_window_marks_nothing` (plan:137) are store-level and cannot show either race. A wall-clock "within a second" assertion is also a flaky test on a three core runner; the cost is the keyed open (SQLCipher key derivation) plus the secret lookup plus the process start. Fix: say who owns the mark (a pending row the daemon folds in at its next sample, with the one-second claim measured from the tray's click to that row), and test the daemon writing after a mark.

[finding: I8] CONFIRMED. Stale pins and order. Review Focus 3 says "Pinned in T3: `an_unreadable_key_keeps_capture_off`" (plan:44); the name appears in no task's Step 1 (T3 lists four secret tests, plan:105), and capture does not exist at T3. `no_way_to_ask_keeps_it_off` (plan:93, T2) tests "turning it on", built in T6. `brain status` warning from 30 days before a profile lapses (plan:83) has no test and no stated way to read an installed profile's expiry. Fix: move the first two to T6, add the third to T1.

[finding: I9] CONFIRMED. Spec sentences with no task, test or `## Not Built` line.
- The read guard: spec:109 "the menu bar spec's, unchanged" and spec:23 "kept". The menu bar spec's item 4 is a `brain hook pre-tool` PreToolUse hook that denies any call naming the screen folder, with a CLI classification test. `grep pre-tool` finds nothing in main's `crates/` or `plugin/` and nothing in the port's tree (`git ls-tree` shows only `hook.rs` and `hooks.json`). No task builds it.
- `docs/limits.md`: spec:94 and spec:27 say the key on Windows and Linux and paging are "said in `docs/limits.md`"; plan:38 lists the page but no task edits it. Every bullet there needs a pinning test by name (`rules.rs:1229-1256`), and paging has none.
- Moving older history (T7 `older_history_moves_once`, spec slice 3 "menu bar calls 1 and 4"): the spec body never describes it, and the derived-copy rule (`CODING_STANDARDS.md:6`) asks what happens when the source is edited, removed, returned or moved. Call 4, copying a client list, overlaps the directory in `brain-hours` (`crates/brain-hours/src/directory.rs`).
- Spec:71, spec:72: the `client` kind has no writer. `screen_cmd` lists `never` and `again`; the port's `never.rs` holds `apps` and `sites` only (port `never.rs:16-22`) in `never.json`, and its `never` table checks kinds `profile`, `company`, `person` (port `0001_screen.sql`). "A folder they marked private named in the title" has no source at all. `Rules::load(store, directory)` reads from where?
- Spec:27 and spec:84: Wayland with accessibility on. T9 tests `a_wayland_browser_is_gated` only; no test or Live check reads a Wayland window through AT-SPI, and T11's Linux machine is Xvfb (X11). Either cut Wayland from Done means 1 or add the check.
- Spec:102 the shortcut: no T10 test (registration, a taken key, Wayland having none).
- Spec:58 stretch rules: tests cover two minutes away and fifteen minutes, not idle, pause or lock closing a stretch, nor the identity rule (same scrubbed title, or same host in a browser).
- Expiry: `expiry_removes_segments_after_90_days` is store-level; no T6 test shows the capture job calls it (the port's `prune` has no caller). R13.
- R9: no test drives `resume` after `pause`, `on` after `off`, or capture returning when the tray comes back.
- Older daemon (`CODING_STANDARDS.md:5`): the new launch agent and bundle layout are reread by the last released daemon; no test or recorded run.
- Spec:90 says the tray tells when a Screen Recording grant lapsed; `a_lapsed_screen_recording_grant_is_said` is the probe's, nothing tests the tray's word.
- Spec:44, review 1 I12: no refusal for an unsigned or other-team nested `brain-tray` or library inside the bundle.
- `screen_store_has_one_door` (T5) names no allowed paths; T6 puts the job in `daemon.rs` or "a capture job module" (plan:132). Say which file may open the store.

[finding: I10] CONFIRMED. Interfaces and types are still partly undefined. T6 gives `Window { app: Frontmost, ... }`, `Rules::load -> Result<Rules, Unreadable>` and `gate -> Result<(), Gated>` (plan:135) and no definition of `Gated`, `Unreadable`, `Frontmost` (the port's has `bundle_id`, `name`, `pid`), nor the `Probe` methods the new fields need (`password_focused`, a window identity for `a_window_changed_mid_read_drops_the_sample`; the port's trait has `secure_input` only and compares `pid` and `bundle_id`). T1 has no Interfaces block for `program()`; it lives in `brain-platform` (`service.rs`) while `install_dir` and `exe_name` live in `brain` (`update.rs:57,73`), so its inputs are open.

[finding: I11] CONFIRMED. `## Library contract` (plan:70) still holds no table, and tasks have no step that writes one, though its own text says "written in the task before code". It lists `tray-icon`, `global-hotkey`, `atspi`, `x11rb`, `security-framework`. Missing although the tasks wrap them: the `objc2` family (T7), `windows` (T8; main already has `windows-sys` 0.61 at `brain-platform/Cargo.toml:21`, a second binding crate), SQLCipher and `zeroize`. Row that already matters: `tray-icon` 0.25.1 defaults to `muda-libxdo` and `libappindicator` (its `Cargo.toml` `[features]`), so the Linux job needs `libxdo-dev` as well as GTK 3 and libayatana-appindicator (plan:163 omits it), and a `ksni` feature exists that needs none of them. Second executor (plan:50) has no line per option and covers T7 to T9 only: T1 (Mac), T2 (Windows and Linux), T3 (three backends), T4 (three CI jobs), T10 (three loops) and T11 are not assigned. Under bare Xvfb nothing sets `_NET_ACTIVE_WINDOW` (no window manager), so `the_active_x11_window_is_read` either sets the property itself or the job runs a window manager; say which. Once T4 lands, a Linux cloud session cannot `cargo check --target x86_64-pc-windows-msvc` the workspace (the vendored OpenSSL build script needs a Windows toolchain); `cargo check -p brain-platform --target ...` still works (the crate has no SQLite dependency) and is what T8's cloud builder should be told.

[finding: I12] CONFIRMED (the metadata claim from cargo's documented behaviour, SUSPECTED as to the exact JSON). `brain_links_no_gui_crate` (plan:24) "reading `cargo metadata` features for `brain`": `cargo metadata` resolves the whole workspace, so `brain-platform`'s `gui` shows as enabled because `brain-tray` is a member, whatever `brain` asks for. The repo's own precedent is `cargo tree --locked -p brain -e normal,features` (`ci.yml:70`). Also `ci.yml:62-63` runs `cargo clippy --workspace` and `cargo nextest run --workspace`, which unify `gui` into the `brain` test binaries, so every CI job that builds the workspace needs the GTK packages, not only the Linux test job, and the release runner for `cargo build -p brain-tray` on Linux (`release.yml:60` builds only `-p brain` today) needs them too. Fix: the check walks `cargo tree -p brain`, with a planted fixture; list the packages for each job.

[finding: I13] CONFIRMED. T3 and the sync plan's Task 9 disagree on the same file, and the plan's "whichever lands first" does not settle it. `secret.rs` does not exist on main (`ls crates/brain-platform/src`), and the sync plan says Modify. Backends: sync uses `keyring-core` with `apple-native-keyring-store` feature `protected`, `windows-native-keyring-store` and `zbus-secret-service-keyring-store` (sync plan lines 534-540); this plan's Library contract names `security-framework`. Tests: sync backs them with an owner-only file in debug builds with `BRAIN_TEST_SECRETS=1` and has `a_release_build_with_no_secret_store_refuses`; T3 runs the real store, with a "temporary keychain file" on macOS CI, which the `protected` data-protection backend cannot use. The same fact is tested twice under two names (`two_data_folders_do_not_share_a_secret` here, `two_data_folders_never_share_a_secret` there; R1). The interfaces match (`store`, `load`, `forget` over `&Dirs`, `Zeroizing`). Fix: T3 adopts the sync plan's backends and test names, and its macOS CI claim is dropped to the Live check.

#### Minor

[finding: M1] CONFIRMED. The worktree is behind `origin/main`. The spec says it is written against `8e705d36`; main is `d7186f09`, with `connect.rs` (+454), `plugin.rs`, `hook.rs`, `cli.rs`, `mcp.rs` and `plugin/hooks.json` changed. Every `connect.rs`, `mcp.rs` and `cli.rs` line cite in plan:78 has moved (I2). Merge main before the first task, and cite symbols, not lines.

[finding: M2] CONFIRMED. `screen_text_never_leaves` (plan:124) puts the canary "in title, address, app name", which the store holds on purpose (spec:54), and part 1 never produces window text (its probe panics on it), so no text canary can be injected. The guard is then a title canary; say so, and put the text and OCR canary in part 2's check as spec:113 does.

[finding: M3] CONFIRMED. `the_release_checks_what_an_update_checks` (`rules.rs:1296-1312`) asserts the exact signing strings in `sign-macos.sh` and `release.yml`. T1 edits both and the plan does not name the test, nor what identifier a nested `brain-tray` is signed under.

[finding: M4] CONFIRMED. `each_item_runs_its_brain_screen_command` (plan:175) says "items and words as spec section 5", and spec:101 sends the reader to the menu bar spec's "The menu bar item", which is on `origin/worktree-brain-menu-bar-spec`, not on main. Quote the list in the spec. The three deletes (last 15 minutes, last hour, today) have no named command and flags among `forget`, `off --delete`, `never`.

[finding: M5] CONFIRMED. T10's Files omit `scripts/install.sh`, `scripts/install.ps1` and `scripts/windows-runtime.py`. `install.sh:70` copies the whole release folder, so `brain-tray` rides along; the Windows runtime script and the installer test should be read once for a second binary. `a_second_tray_exits` and `quitting_the_tray_frees_the_lock` can run headless only if the lock sits apart from the loop; say so.

[finding: M6] CONFIRMED. The Container check (plan:15) cites the spec's, which names the new process and the new store by their gaps and holds: the keyed file is a store, not a cache, and the tray talks through a lock and commands, so the stage-trace rule does not bite. Held. One thing the spec should still say: `brain.db` is not considered as the segment store (its backups and copies are the reason it cannot be, which is the point of I4).

### Claims Checked

| Claim | Result |
|---|---|
| `LAYERS` at `source.rs:9-20`; `brain-screen` between `brain-hours` and `brain-release` | Holds. `brain-screen` reads `brain-hours` (directory) from above. `brain-tray` is not yet in `LAYERS`; `layers()` flags an unlisted crate (`source.rs:388-395`). |
| `platform_code_lives_in_one_crate` at `source.rs:436` | Holds. `cfg(feature = "gui")` is not platform to `names_platform` (`source.rs:207-240`). |
| `one_connection_opener` | Holds (`source.rs:326`); I4. |
| `confined_isolates_external_binaries` at `rules.rs:766` | Holds; list is `BRAIN_LAUNCHCTL`, `BRAIN_OPEN`, `BRAIN_AGY` (I6). |
| `db::open` at `db.rs:78-82` | Holds; about 25 callers (I4). |
| `daemon.rs:51-73` intervals | Holds. |
| `fs::Lock` at `fs.rs:514-516`; "daemon checks it before every sample" | Holds: `Lock::is_held` (`fs.rs:550`) is a shared probe, `try_acquire` takes the lock; a second tray gets `None`. The lock file must exist (`is_held` is false when it does not). |
| Spec's `Cargo.toml:15` | Holds (`rusqlite` `bundled`, `functions`). |
| Spec's `update.rs:217-235` | Holds (`meets`, `update.rs:217-244`). |
| Spec's `dialog.rs:47-49`, `service.rs:13` | Hold (macOS only). |
| `scripts/sign-macos.test.sh`, `release.yml`, `build-pkg.sh`, `pkg/scripts/postinstall`, `docs/release.md` exist | True. |
| `crates/brain/tests/it/update.rs`, `service.rs` exist | True. |
| The port has `store.rs`, `clean.rs`, `capture.rs`, `walk.rs`, `probe.rs`, `catalogue.rs`, `never.rs`, `types.rs`, scrub fixtures | True; sizes in I5. It has no macOS probe, no one-door rule, no canary, no `exclude_from_backup` on main. |
| Port `Probe` and `FakeProbe` | `FakeProbe.calls` records each call; `panics` fires once, one name; `Capturer::tick` catches panics (I3). |
| Sync plan Task 9 and 9b interfaces | `store`, `load`, `forget` match T3; dialog `Ask::{Show, Type}` plus yes or no; backends and tests differ (I13). `secret.rs` is absent on main. |
| `rusqlite` `bundled-sqlcipher-vendored-openssl` keeps FTS5 and `functions` | `libsqlite3-sys` 0.39.1 `build.rs:177` sets `SQLITE_ENABLE_FTS5` for every bundled build; `functions` is a rusqlite feature, independent. Not built here. |
| `ll-core` pulls `rusqlite/bundled` | True (`ll-core-0.2.3/Cargo.toml:78-83`); features union, SQLCipher source wins (`build.rs:141`). |
| `tray-icon` needs GTK 3 and libayatana | Defaults pull `libappindicator` and `muda-libxdo`; `ksni` is an option (I11). |
| `tray-icon`, `global-hotkey`, `atspi`, `x11rb` in `Cargo.lock` | None are; `--locked` CI needs the lock edits in each PR. |
| Dates Sat 19 Dec and Wed 30 Dec 2026 | Both are those weekdays. |
| No en dash, em dash in plan or spec | True (grep). No personal names found. |
| `## Live check`, last task running it | Present (T11, plan:56-61, 179-186); the plan lists the bridge update from the last release. |
| `## Handoffs` | The App ID and sync lane items are there. The Mac and Windows tray starter is not (B1). |
| `## Not Built` against spec Not goals | Matches spec:37. The read guard and moving older history are in neither (I9). |
| Size rules `## Size` | Fail for T1, T5, T6, T7 (I5). R14 hits `clean.rs`, `walk.rs`. R13 is on durability and expiry (I4, I9). R1 hits the doubled secret test (I13). |
| Global constraint guards | Constraints 1, 3 and 4: see I3, M2. Constraint 5 holds. 6: I12. 7: holds (names exist). 8: I6. 9: no size test exists in the repo, said honestly at plan:27. 10: the push's public words check. |

### Commands Run

- `pwd && git log --oneline -3` in the worktree: HEAD `aabffd73`.
- `shasum -a 256` of the plan: `4b540346...7c7582`.
- `git show origin/menu-bar-1a-store:<path>` for `migrations/0001_screen.sql`, `store.rs`, `never.rs`, `lib.rs`, `capture.rs`, `probe.rs`, `Cargo.toml`, `fs.rs`; `git ls-tree -r` for the port's screen files; `git show 8db21374` and `e2336519` (the port's CI and opener commits); `git show origin/worktree-brain-menu-bar-spec:docs/specs/2026-12-02-brain-menu-bar.md` for the read guard and move.
- `git show origin/docs/b2-e2ee-sync-plan:docs/omit/plans/2026-12-18-b2-e2ee-sync-plan.md` into a scratch file; read Tasks 9 and 9b and the order table.
- `grep -rn` over `crates`, `scripts`, `plugin`, `pkg`, `.github` for `exe_name`, `current_exe`, `brain-current`, `SUPPORTED`, `can_ask`, `supported()`, `launchctl()`, `pre-tool`, `exclude_from_backup`; `git grep` of the same on `origin/main`.
- `wc -l` on `source.rs` (1,622), `rules.rs` (2,594), `db.rs` (668), `daemon.rs` (1,685), `cli.rs` (2,545), `mcp.rs` (2,345), `fs.rs` (1,004), `service.rs` (207), `update.rs` (413), `dialog.rs` (133), and the port's files.
- `cargo tree --locked -i libsqlite3-sys -e features --offline`: shows `ll-core` among the crates enabling `rusqlite/bundled`.
- Read `libsqlite3-sys-0.39.1/build.rs`, `ll-core-0.2.3/Cargo.toml` and `tray-icon-0.25.1/Cargo.toml` from the local registry.
- `git diff --stat 8e705d36 origin/main`: main has moved (M1).
- Not run: `cargo build` with SQLCipher, `cargo nextest`, any test; none is runnable read-only, and the plan's commands have nothing yet to run.

### Deferred Contradictions

- Who owns the mark: T6's capture job and `brain screen mark` both write it (I7).
- The starter for `brain-tray`: T2 (login start), T10 (the binary) and T6 (`on`) each assume another does it (B1).
- Secret backends and test backing: T3 and the sync plan's Task 9 (I13).
- The `Probe` trait: T6 owns the trait; T7, T8 and T9 each add the methods they need (password focus, window identity); the plan does not say who adds them first (I10).
- The keyed opener's `Durability` and file name: T4 decides, T5's expiry and delete and T7's history move depend on it (I4).
- Where `program()` takes its input: T1 puts it in `brain-platform`, while `install_dir` and `exe_name` live in `brain`.

### Not Checked

- The SQLCipher build and its CI time on three jobs (the plan's own stop rule, plan:115); settled by one CI run of T4.
- Whether `codesign --verify --strict --deep -R=...` applies the requirement to nested code (I9); needs a signed fixture bundle on a Mac.
- Whether a keyed `VACUUM INTO` writes an encrypted copy (I4); needs the SQLCipher build.
- Whether the data protection keychain works from an unsigned test binary (believed not); T1's spike.
- Whether GitHub's Windows runner gives UI Automation a desktop, and whether the Ubuntu runner carries the GTK and `libxdo` packages; one CI run.
- The menu bar spec's menu words beyond the lines read, and part 2's spec (not read).
- The actual size of each task in lines; the counts above are the port's, plus judgement for new code.
