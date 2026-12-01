### Verdict

**PLAN AFTER FIXES**

The desk-side facts hold up well. The gaps are in brain's own structure: the crate layering for the probe, the SQLCipher switch, and the guard and capture-gate labels. None needs Robin's calls changed.

### Findings

#### Blockers

[finding: none]

#### Important

[finding: I1] CONFIRMED. `bundled-sqlcipher` breaks the Windows build. Spec l.154 says it replaces `bundled` "for the whole binary" and that `brain screen` just says macOS only elsewhere. The release workflow builds `x86_64-pc-windows-msvc` (`.github/workflows`, `windows-*) target=x86_64-pc-windows-msvc`). libsqlite3-sys 0.39.1 (the version in `Cargo.lock`) `build.rs:214-217` panics on Windows with "Missing environment variable OPENSSL_DIR" unless `bundled-sqlcipher-vendored-openssl` is on. Linux needs an OpenSSL too. A plan written as stated fails CI on Windows. The spec must say which feature, whether it is gated or vendored, and that the cost lands on all targets, or keep SQLCipher macOS-only and feature-gated. FTS5 is fine under SQLCipher (`build.rs:177`); `brain-index` already uses it (`crates/brain-index/migrations/0001_notes.sql:30`).

[finding: I2] CONFIRMED. Encryption has no path through `db::open`. Spec l.151 says the store migrates "through `db::open`"; l.154 makes it SQLCipher-keyed. `db::open(path, migrations)` (`crates/brain-index/src/db.rs:21`) takes no key, and the repo rule `one_connection_opener` (`crates/brain-repo-rules/tests/source.rs:305-311`) bans `Connection::open` anywhere else. `PRAGMA key` must run before `use_wal` and the migrations. The spec must say `db::open` grows a key parameter (touching every caller) or that a sibling opener is added and the rule amended. As written a plan breaks the rule or cannot build call 3.

[finding: I3] CONFIRMED. Layering for the probe is contradictory. The spec puts the macOS probe in `brain-platform` (l.150) and the store, loop and scrubbing in a new `brain-screen` that "builds and tests on every platform with the fake probe". `LAYERS` (`source.rs:9-17`) forbids upward dependencies. If `brain-screen` defines the `Probe` trait, `brain-platform` cannot implement it. If `brain-platform` defines it, the probe's reading types move down into `brain-platform`. The spec must place the trait and its data types, and name where `brain-screen` sits in `LAYERS`. Every 1a and 1b task reads this.

[finding: I4] CONFIRMED. "No switch exists" and the consent anti-goal are not held by the commands. The spec lists `brain screen on`, `off --delete`, `forget`, `never`, and `brain clients mark|remove` as plain CLI commands (l.158-166), and says an agent's shell can run any command (l.18, l.213). Anti-goals (l.90) include a recording started without the person's yes. An agent could turn capture on with no yes, delete history, or unmark a client from no-AI. The spec accepts this for the call door (l.213) but does not say so for these. State it, or require a person-only step, for example refusing `on` when stdin is not a terminal and no menu is attached.

[finding: I5] CONFIRMED. "No indicator, no capture" is not enforced. `menu.lock` (l.142) is a plain file lock; any process, an agent's shell included, can take it, and the daemon then captures with nothing on screen. That is an anti-goal (l.90) and Done 6. Either the daemon verifies the holder is the signed menu app, or the spec names the gap. Related: `service.rs:10` has one `LABEL` and `Launchctl.start` takes only a plist, so "a second launch agent ... reuses service.rs" (l.144) needs a label parameter. Small, but not "no new mechanism".

[finding: I6] CONFIRMED. Done 3 overclaims: "a session's shell and file tools are refused on the store". The spec itself says the guard "is not a sandbox: a path built at run time gets past it" (l.189), and it fails open past 250 ms (`crates/brain/src/hook.rs:24,62-70`). The proof (l.191) tests four literal forms. Reword Done 3 to "a literal reference to the store is refused"; the real wall is encryption (call 3). If Robin picks file modes alone, the claim is mostly empty, so Done 3 should be conditional on call 3.

[finding: I7] CONFIRMED. Done 4 ("never runs two capturers", "stops if desk starts again") over-promises. The switch checks desk "hourly, and at every start" (l.224), so desk can run alongside for up to an hour, and the turn-on check is a race. Desk's enabled flag is real (`crates/desk-screen/src/store.rs:147,151`, `screen_settings`), but a read-only open of a WAL database with desk quit and an uncheckpointed WAL can fail on `-shm` creation. Say the interval honestly, or watch desk's file, and say what a failed read-only open does. It should fail closed, not read as "desk is off".

[finding: I8] SUSPECTED. The canary test's "every `brain` subcommand" (l.191) would run `brain update`, `start`, `stop`, `connect`, `meet`, the daemon and others, which touch the network, launchd or the real home. Scope it: walk the CLI list, run only classified read-only or sandboxed commands under a fake `Dirs`, and fail on any command left unclassified. Otherwise "covered without editing the test" cannot be built safely.

[finding: I9] CONFIRMED. The new repo rule (l.186) is said to work "the way the rule on `db::open` works". That rule is a string match on `Connection::open` (`source.rs:305-311`). The screen store is opened through `db::open`, so that scan cannot see it. The new rule is a different kind, a scan for the screen folder across crates. Say what it matches; the canary proof leans on it.

#### Minor

[finding: M1] CONFIRMED. "seven slices, eight PRs with 1 split" (l.249): the list at l.241-247 has seven items with 1a and 1b already split, so seven PRs. Slice labels in the prose ("after slice 4") are the labels, not list positions.

[finding: M2] CONFIRMED. Switch step 3 reads "from a read-only open of desk's file" (l.220), but company ids and no-AI marks come from desk's `crm.sqlite` match index (`apps/desk/src-tauri/src/app/launch.rs:61`; `desk-exclude/src/lib.rs:175`), a second file. The never list and chat opt-ins are in `screen.db` (`desk-exclude/src/schema.rs:7,13`, applied through `screen_known`), so that part holds. Name both files.

[finding: M3] SUSPECTED. The Keychain claim (l.154, l.190) depends on the item's partition list. If it includes `apple:`, `/usr/bin/security` can read it. Say the ACL is the team ID alone and that the spike checks `security find-generic-password -w` is refused.

[finding: M4] CONFIRMED. The `--client` and `--from-menu` design fits `crates/brain/src/meetings.rs:42-60` and `extension.rs` (`process::replace_with`, stdio inherited). The spec should say `--from-menu` is passed on to `brain-meet`, since only `--no-ai` is stripped today (`meetings.rs:46`). The guard hook also needs `plugin/hooks.json` amended with a matcher and `pre-tool` handled beside `post-write` in `hook::main` (`hook.rs:36-46`). It prints a decision object, not brief text.

[finding: M5] SUSPECTED. The guard names desk's folder "until it is gone" (l.189); say who removes that string and when.

### Claims Checked

| Claim | Result |
|---|---|
| desk menu items by state, `tray.rs:50-88` | Held (`menu_items`, matches l.35-37). |
| Day 04:00, tomorrow, 90-day retention hourly, `Purge::Pending` | Held (`screen_task.rs:14-35,173-188`). |
| Capture on its own thread `:105-141` | Held. |
| Client hours error never zero (`client_hours.rs:18-37`) | Held. |
| No-AI filter, `NotSynced`/`Syncing` (`desk-exclude/src/lib.rs:159-185`) | Held. |
| Desk wake channel `screen_task.rs:368-387` | Held. |
| `desk-screen` has probe, capture, clean, scrub fixtures, mac AX | Held (file list on origin/main). |
| `desk-exclude/tests/filter.rs`, `no_ai_set.rs` exist | Held. |
| `service.rs:39-99` bare launchd agent | Held; single `LABEL` (`service.rs:10`). |
| `meetings.rs:30-60`, held folder in data | Held. |
| `Terminal` protocol `Record.swift:8-17`; `Check.swift:88` | Held. |
| `Package.swift:7` macOS 26 | Held. |
| `db::open` `db.rs:21`; platform rule `source.rs:382` | Held (see I2, I9). |
| Hook budget 250 ms, exits 0 (`hook.rs:24`) | Held. |
| `docs/release.md:29` signature check | Held. |
| Brain design `:276`, `:324-348`; later `:18`, `:38-50`; own-store `:309` | Held. |
| Desk retirement 33,606 segments (`:22`), call C (`:192`) | Held. |
| `screen.db` mode `0644`, 316 MB | Not verified, by instruction. The design spec also says `0644`. |
| Retirement slice 15 guard absent from plugin | Not checked. |

### Commands Run

- `pwd && git log --oneline -3`: correct worktree, `79a28dd` on `1bcbbdb`.
- `git show origin/main:<path>` in omit-monorepo for `tray.rs`, `screen_task.rs`, `client_hours.rs`, `desk-exclude` and `desk-screen` files: all present.
- grep of `libsqlite3-sys-0.39.1/build.rs`: the Windows panic, FTS5 flag.
- `omit-run standards` was not run (the compound command was refused and I did not retry).

### Questions For The Author's Human

1. Is SQLCipher expected on Windows and Linux builds too, or macOS only and feature-gated? It sets I1 and the `db::open` change in I2.
2. Should `brain screen on` and `off --delete` refuse when no person is at the menu (I4)? That is Robin's call on how strict "the person's yes" is against an agent with a shell.

### Deferred Contradictions

- "What is left to the builder" (l.265) defers whether the menu reads state by command or from a state file. The icon (slice 3), `brain screen state` (1a) and the desk check (slice 4) all read it. Settle it: command only.
- How `brain screen state` reads desk's enabled setting is deferred, but the two-capturer rule, slice 1b and slice 4 depend on it (I7).

### Not Checked

- The design-rules pass (`omit-run standards`) against the new crate and the hook.
- Whether a bare launchd `brain` holds Accessibility and Screen Recording across `brain update` and reads the Keychain key silently. The spec's spike covers it; I could not run it.
- Desk's live `screen.db` mode and size, and whether desk slice 15's guard has landed.
- `Record.swift:50-157` and `Terminal.swift:38-65` in detail, and whether the line protocol can carry `keys()`.
