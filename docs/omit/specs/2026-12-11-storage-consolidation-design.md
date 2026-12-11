# Consolidate Brain's Owned SQLite Databases into `brain.db` and `cache.db`

Status: locked, 11 Dec 2026. Nothing here is built. This repository is public, so it holds only what brain itself does. Ships after `v0.9.0` (`221e09e9`), in order: Pre-fix 0a (`hours-copies`) and Pre-fix 0b (named `schema_migrations`), then Phase 0 (rehearsed on an isolated scratch copy of a 14,000-note vault against `brain quality`'s recall bar before merge), followed by `brain people` and `RECIPE = 2`.

## Intent

`brain` on `origin/main` (`221e09e9`, `v0.9.0`) currently opens **seven** separate SQLite databases in its data folder:
- **Five brain-owned truth stores**: `store.db` (`crates/brain-index/src/files.rs:4`), `hours.db` (`crates/brain-hours/src/store.rs:14`), `transcripts.db` (`crates/brain/src/sessions/mod.rs:42`), `activity.db` (`crates/brain/src/usage.rs:34`), and `verdicts.db` (`crates/brain-reflex/src/lib.rs:22`; empty `REGISTRY` on `main` today).
- **One brain-owned cache**: `index-2.db` (`crates/brain-index/src/files.rs:6`).
- **One external-crate diagnostic store**: `traces.db` (`crates/brain-reflex/src/lib.rs:21`, `crates/brain/src/calls.rs:170`), created, migrated (`PRAGMA user_version`), and pruned by the published crate `omit-agent-trace 0.1.0` (`Cargo.toml:28`).

This fragmentation already causes four concrete defects across the six brain-owned files:
1. **Unbacked-up truth**: `store-copies/` (`crates/brain-index/src/files.rs:10`, `store.rs:455-479`) snapshots `store.db` alone. `hours.db` (client directory and placed hour spans) and `activity.db` (`gaps`, `misses`, `slips`, `counts`, `sends`) have zero daily copies and are silently recreated empty if lost (`crates/brain-hours/src/store.rs:40`, `activity.rs:113`).
2. **Broken relational integrity**: `people` lives in `store.db` (`crates/brain-index/migrations/store/0003_people.sql`) while `clients`, `client_domains`, and `projects` live in `hours.db` (`crates/brain-hours/migrations/0001_hours.sql:7-40`), preventing foreign keys across `brain people`, `sources`, and `hours`.
3. **Multi-file privacy purges**: Note purges (`crates/brain/src/daemon.rs:370-420`), session deletes (`crates/brain/src/sessions/mod.rs:704`), and reflex purges (`crates/brain-reflex/src/lib.rs:155-186`) fan out across separate database files with partial-failure glue.
4. **Positional migration arrays**: `crates/brain-index/src/db.rs:14-18, 296-324` tracks schema versions by slice length (`migrations.len()`), causing merge conflicts across parallel branches and incentivising new `.db` files per feature.

Phase 0 collapses all **six brain-owned SQLite files** into **exactly two files** (`brain.db` and `cache.db`), leaves `omit-agent-trace 0.1.0`'s external `traces.db` untouched as the single named third-party file (`2 + 1`), and locks that boundary in `brain-repo-rules`.

## Vision

The numbers are the principles of `VISION.md`:
- **2, never in the way**: `cache.db` keeps ~60 to 80 MB of vectors, FTS5 inverted indexes, and unlabelled hook verdicts out of `brain.db`'s daily `VACUUM INTO` copies. High-rate per-search `activity_counts` writes open `brain.db` with connection-local `PRAGMA synchronous = NORMAL` (matching `activity.rs:113` today) so searches pay zero extra `fsync`, while user-told mutations commit with `synchronous = FULL`.
- **4, a privacy hole or a defect that puts brain in the way jumps the order**: The `#no-ai` (`kept_from_ai`) index filter ships in its own standalone privacy PR so it jumps the feature queue without altering Phase 0's byte-identical recall gate.
- **5, local first (nothing leaves the person's machines except where they said yes)**: Consolidating local truth into `brain.db` does **not** make `brain.db` a blind whole-file sync unit. `sync-core` and any remote sync peer must replicate through an explicit **per-table sync allowlist**: notes, people/organisations, sources/items, and session privacy fences sync when sync is on; `hours` stay on the machine by default and ask one plain question once when both `sync` and `hours` are on ("let brain answer questions about your hours when your laptop is shut?", Principle 3, syncing only within the owner's own workspace with machine-scoped span keys so two machines never collide, and **never** across a shared-vault or cross-account relay grant); `gaps` and `cache.db` (`session_exchanges`) stay strictly machine-local.
- **6, brain archives instead of deleting**: Pre-upgrade legacy database files move into `legacy-pre-brain-db/` (mode `0700`), are **never automatically deleted**, and have their folder size reported in `brain status` and the release notes so the archive is never forgotten.
- **7, a recall regression is a top bug**: Phase 0 makes zero ranking or filter changes and must match pre-upgrade `brain-search-test-set.jsonl` hits and scores byte for byte on an isolated scratch copy of a 14,000-note vault (`scripts/eval-search.py` updated in the same PR).
- **8, say only what a release does**: Documented in `ARCHITECTURE.md` and release notes (including restarting open MCP sessions) in the release that ships it, alongside explicit amendments to the three earlier specs listed in Ruling 9.

## Design

### Ruling 1: The `2 + 1` Database Boundary and the Delete Promise

1. **`brain.db` (`Durability::Full` for told state, backed up daily to `brain-copies/` keeping the newest 7)**:
   - Holds every piece of non-recomputable truth, consent, and privacy fence across notes, people, hours, activity, and session fences.
   - Holds **no raw session prose** (`session_exchanges`), matching `docs/specs/2026-11-30-own-store.md:62` ("History ... holds no body text ... The one copy of words the store keeps is `confirmed_words`"). When a note's `confirmed_words` row is purged for a secret or skipped folder, the purge opens each file in `brain-copies/` and deletes that row with `secure_delete = ON` and `wal_checkpoint(TRUNCATE)`.
2. **`cache.db` (`Durability::Normal`, `secure_delete = ON`, never backed up, never synced)**:
   - Holds the vault search index (`notes`, `notes_content`, `notes_fts`, `vectors`, `links`, `skipped`), local session exchange text and its same-file FTS5 index (`session_exchanges`, `session_exchanges_fts`, `session_records`, `session_seen`, `session_titles`, `session_reads`), and `verdicts.db` tables (`reflex_verdicts`, `reflex_verdict_sources`, `reflex_picks`).
   - Because `session_exchanges` and `session_exchanges_fts` stay together in `cache.db` (never copied into `brain-copies/`), `brain transcripts` deletes and folder skips honour `ARCHITECTURE.md`'s exact promise ("Every removal leaves no bytes in the file or its log") while keeping SQLite's same-file external-content FTS5 triggers intact.
   - Across normal index rebuilds (`Index::building` -> `cache.db.building`), valid `vectors` (`take_vectors`, `crates/brain-index/src/embed.rs:213-245`) **and** valid `session_exchanges` / `records` / `seen` / `titles` / `reads` (`take_sessions`, filtered by `brain.session_tombstones` and `brain.session_skips`) carry over from the previous `cache.db`, so exchanges continue to outlive pruned 30-day CLI JSONL files across rebuilds.
   - **Stated loss if `cache.db` itself is lost or deleted (`rm cache.db`)**: `cache.db` is unbacked-up local state, not zero-loss for aged session prose. Deleting or losing `cache.db` loses `session_exchanges` whose raw CLI JSONL files have already been pruned from disk (>30 to 90 days) and loses unlabelled 90-day `reflex_verdicts`, while preserving 100% of `brain.db` (every consent switch, skip fence, tombstone, note record, person, hour span, gap, and miss) and rebuilding all vault search hits and still-present CLI session JSONL files. Backup documentation states plainly: "your notes and settings are backed up; raw AI session transcripts are a local cache, and older ones can go if that cache is lost; what brain saved from them stays."
3. **`traces.db` (external crate `omit-agent-trace 0.1.0`, `Cargo.toml:28`)**:
   - Left untouched as the single external-crate database (`runs`, `spans`, `span_sources`, `events`, `cases`, `case_sources`, `scores`, `score_sources`, versioned by `PRAGMA user_version`). Explicitly **not backed up** by `brain-copies/` and **not synced**, so no operator assumes daily copies cover diagnostic traces. Folding `traces.db` into `cache.db` is out of scope for Phase 0 unless `omit-agent-trace 0.2.0` first ships a connection-and-table-prefix API.

### Ruling 2: Complete Mechanical Table and `meta` Mapping

Phase 0 performs **zero semantic data model rewrites** (evolving `clients` into `brain people`'s `organisations` happens as an additive migration after Phase 0). Every legacy `meta` table is explicitly mapped so consent switches and sync cursors are never dropped.

| Legacy File | Legacy Table | New Home | Target Table & Exact Rules |
|---|---|---|---|
| `store.db` | `vaults`, `sources`, `notes`, `ids`, `history`, `confirmed_words`, `supersessions`, `people`, `person_names`, `person_facts` | **`brain.db`** | Kept as-is. |
| `store.db` | `meta` | **`brain.db`** | `meta` (retains `share.offs`, `restored.gap`, `notice.*`, `vault.left.*`, plus `schema_version` maintained as total applied migration count). |
| `hours.db` | `clients`, `client_domains`, `client_contacts`, `projects`, `project_signs`, `settings`, `hour_spans`, `weeks` | **`brain.db`** | Kept as-is (`settings` keeps its name so `Hours::setting` is unchanged). The 7 `directory_version` triggers (`0001_hours.sql:48-70`) become a 3-line Rust increment inside `Hours`'s 5 directory-mutating methods (`crates/brain-hours/src/store.rs:45-136`) so `brain.db` migrations stay trigger-free under `store_migrations_only_add`. |
| `hours.db` | `meta` | **`brain.db`** | `hours_meta` (copies any key other than `schema_version`; empty on `0.9.0`). |
| `transcripts.db` | `meta` (`switch`, `paused`, `days`, `agents`, `brain` scrub version) | **`brain.db`** | `session_meta` (excludes `schema_version`; preserves consent switch and pause state). |
| `transcripts.db` | `skips`, `tombstones`, `buried` | **`brain.db`** | `session_skips`, `session_tombstones`, `session_buried` (zero prose words; durable privacy fences). |
| `transcripts.db` | `exchanges`, `exchanges_fts`, `records`, `seen`, `titles`, `reads` | **`cache.db`** | `session_exchanges`, `session_exchanges_fts` (`content='session_exchanges'`, `secure-delete=1`, and its 3 same-file FTS5 triggers), `session_records`, `session_seen`, `session_titles`, `session_reads`. |
| `activity.db` | `meta` (`usage_first_day`, `usage_off_through`, `slips_since`, store `id`) | **`brain.db`** | `activity_meta` (excludes `schema_version`). |
| `activity.db` | `counts`, `sends`, `gaps`, `misses`, `slips`, `shown` | **`brain.db`** | `activity_counts`, `activity_sends`, `gaps`, `misses`, `slips`, `room_shown`. |
| `verdicts.db` | `verdicts`, `verdict_sources`, `picks`, `meta` | **`cache.db`** | Moved **whole** as `reflex_verdicts`, `reflex_verdict_sources`, `reflex_picks`, `reflex_meta` (`REGISTRY` is empty and no non-test label writer exists today, preserving foreign keys intact). |
| `index-2.db` | `notes`, `notes_content`, `notes_fts`, `vectors`, `links`, `skipped`, `meta` | **`cache.db`** | Kept as-is. |
| `traces.db` | All 8 `omit-agent-trace` tables | **`traces.db`** | Untouched external crate file. |

When `Index::open` opens `cache.db`, it `ATTACH`es `brain.db` (keeping the attached schema alias `"store"` across `brain-index` and `brain` so existing `known`, `shared_notes` in `crates/brain-index/src/sharing.rs:49`, and all 51 `store.<table>` SQL sites work without gratuitous churn, or renaming in one mechanical commit).

### Ruling 3: Per-Namespace `schema_migrations` Respecting Crate Layering

`brain-hours` and `brain-reflex` sit above `brain-index` (`ARCHITECTURE.md` Layers), so `brain-index` must never import their SQL, and opening `brain.db` from `brain-index` must not fail `Newer` when `hours` migrations are present:

```sql
CREATE TABLE IF NOT EXISTS schema_migrations (
    namespace TEXT NOT NULL,
    id TEXT NOT NULL,
    applied_at TEXT NOT NULL,
    PRIMARY KEY (namespace, id)
);
```

1. **Ownership**: Each crate passes its own `(namespace, &[(id, sql)])` slice to `db::open`:
   - `brain.db` namespaces: `"store"` (`brain_index::store`), `"sessions"` (`brain_index::sessions`), `"activity"` (`brain_index::activity`), `"hours"` (`brain_hours::store`).
   - `cache.db` namespaces: `"index"` (`brain_index::db`), `"sessions_cache"` (`brain_index::sessions`), `"verdicts"` (`brain_reflex::store`).
2. **Per-namespace `Newer` rule**: `db::open` queries `SELECT id FROM schema_migrations WHERE namespace = ?1`. If the database holds any `id` in **that namespace** unknown to the caller's slice, `db::open` returns `Err(Newer)`. Unknown `id`s in *other* namespaces are ignored.
3. **Backward-compatible `meta.schema_version`**: Every migration commit also sets `meta.schema_version` to `(SELECT count(*) FROM schema_migrations)` across all four check sites in `db.rs` (`open_current`, `attach`, `version`, `migrate`), so any `0.8.0` or `0.9.0` binary inspecting a newer database sees a count higher than its slice length and refuses cleanly with `Newer`.
4. **Positional backfill rule**: When `db::migrate` opens an existing database that has `meta.schema_version = k` (`k > 0`) and zero rows in `schema_migrations` for `namespace`, it backfills the first `k` compiled migration `id`s of `namespace` into `schema_migrations` before computing unapplied migrations, so legacy DDL is never re-executed on first open.
5. **Snapshot order (`VACUUM INTO`)**: Preserves `db::migrate`'s exact non-transactional snapshot sequence (`crates/brain-index/src/db.rs:354-365`): acquire `Immediate` txn -> check unapplied IDs in `namespace` -> `tx.rollback()` -> `keep_copy` (`VACUUM INTO <file>.v<total_count>`) -> re-acquire `Immediate` txn -> re-check unapplied IDs -> apply in lexical `id` order -> update `schema_migrations` and `meta.schema_version` -> commit, cleaned up by `drop_earlier_copies` (`db.rs:248-261`). `store_migrations_only_add` (`crates/brain-repo-rules/tests/rules.rs:1356-1403`) continues enforcing additive-only, trigger-free DDL across every `brain.db` migration directory.

### Ruling 4: Locking, Pass Exclusivity, and Cross-File Purge Reconciliation

1. **`writer.lock` stays**: Phase 0 keeps `writer.lock` as the cross-process pass and upgrade mutex (`daemon`, `brain index`, `brain import`, `setup`, `status`, `tutorial`, `upgrade::ready`, and `hours_bridge` remain unchanged) and keeps `daemon.lock` as the single-daemon lock.
2. **Direct SQLite concurrency**: Non-pass writers (`capture`, `confirm`, `hours`, `sessions`, `activity`) write `brain.db` in short `TransactionBehavior::Immediate` transactions (`busy_timeout = 5000 ms`), and `brain hook` writes `cache.db` directly (`Durability::Normal`, `busy_timeout = 50 ms`). No daemon Unix socket is introduced in Phase 0.
3. **Truth-first cross-file purges**: Because SQLite WAL cannot commit atomically across two attached files, any delete or skip affecting both `brain.db` and `cache.db` (such as `brain transcripts` delete/skip) commits the tombstone/skip to `brain.db` **first** (`Immediate` txn), then deletes matching rows from `cache.db` + `forget_wal`. On startup and each pass, an idempotent reconciliation deletes any `cache.session_exchanges` or `cache.notes` rows excluded by `brain.session_tombstones`, `brain.session_skips`, or `brain.notes`.

### Ruling 5: Separate Pre-Phase-0 PRs (No Name Collision)

Three independent, low-blast-radius PRs land on `brain` `main` right after `v0.9.0` while Phase 0 is rehearsed:
1. **Pre-fix 0a (`hours-copies/` for `hours.db` alone)**: Generalise `copy_today`, `copies`, `restore`, and `move_unreadable_aside` (`crates/brain-index/src/store.rs:455-622`) over a file descriptor (~250 lines + tests) so `hours.db` backs up daily to `hours-copies/` (`hours.made`) with its own automatic restore when lost instead of silently opening empty. Leaves `store-copies/` untouched and excludes both `transcripts.db` and `activity.db` (`gaps`/`misses` search words wait for Phase 0's copy-purge path; `hours.db` holds zero free text).
2. **Pre-fix 0b (Named `schema_migrations` in `db.rs`)**: Adds `(namespace, id)` `schema_migrations` support with the positional `meta.schema_version = k` backfill rule, while keeping `meta.schema_version` updated as the applied count across all four `db.rs` sites, tested against both an existing positional database (asserting old DDL does not re-run) and a `0.9.0` schema-count fixture (asserting `Newer` refusal).
3. **Privacy PR (`kept_from_ai` `#no-ai` filter)**: Standalone index-time `#no-ai` filter across `search_my_brain`, `search_company`, recall/brief hooks, and `due`. Shipped separately from Phase 0 so Phase 0's recall benchmark remains byte-identical.

### Ruling 6: Crash-Safe Upgrade, Mixed Versions, and Fence-Preserving Restore

1. **Locks and recovery states**: `upgrade::ready` runs only while holding **both** `daemon.lock` (when starting the daemon; commands yield if `writer.lock` is held) and `writer.lock`.
   - First, if `index.db` (`0.6.0`) exists without `store.db`, existing `U0..U2` upgrades `index.db` -> `store.db`.
   - Second, if `!brain.db.is_file()` and `store.db` (or `hours.db` after 0a) is missing or unreadable while `store.made` / `store-copies/` (or `hours.made` / `hours-copies/`) exists, legacy `move_unreadable_aside` and `restore` run **before** folding; any corrupt optional legacy file is set aside as `<file>.unreadable-<sec>` with a notice rather than half-copied.
2. **Legacy schema catch-up and verified fold**: Whenever `!brain.db.is_file()` and **any** of `store.db`, `hours.db`, `transcripts.db`, or `activity.db` exists:
   - Each present legacy file is copied to `<file>.upgrading` and migrated to its final `v0.9.0` schema using migration lists pinned to the `v0.9.0` tag commit (`221e09e9`; handles `0.8.0` folders lacking `hours.db` or `sessions/0002_typed.sql` without mutating the original legacy files).
   - `brain.db.building` opens (`Durability::Full`), applies all four `brain.db` namespaces, reads every truth and `meta` table via read-only `Connection` handles, and verifies **both row counts and canonical per-table SHA-256 content hashes** against `<file>.upgrading` (aborting and removing `.building` / `.upgrading` on any mismatch).
   - `db::seal` checkpoints and atomically renames `brain.db.building` -> `brain.db`, writes `brain.made`, and **immediately writes `brain-copies/1.<today>.db`** so day-1 restore never falls back to empty.
   - `cache.db.building` builds from `index-2.db` (`take_vectors` preserving all valid `RECIPE` vectors without re-embedding), copies `transcripts.db` exchanges/FTS/reads and `verdicts.db` rows (verifying counts and hashes), and seals to `cache.db`.
3. **Idempotent archive (`legacy-pre-brain-db/`) and mixed-version safety**:
   - Independently of step 2 (so a crash after sealing `brain.db` recovers on the next start), whenever `brain.db` exists and any legacy file (`store.db`, `index-2.db`, `hours.db`, `transcripts.db`, `activity.db`, `verdicts.db`, `store.made`, `store-copies`, `hours.made`, `hours-copies`) exists at top level, `archive_legacy_files` moves it (with `-wal`/`-shm`) into `legacy-pre-brain-db/`. If a target name already exists in `legacy-pre-brain-db/` (for example, a stray file recreated by an un-restarted `0.9.0` `brain mcp` child process before session restart), it moves to `<name>.post-<timestamp>` so the original `0.9.0` archive is never overwritten.
   - Moving `store.made` and `store-copies/` (and `hours.made` / `hours-copies/`) into `legacy-pre-brain-db/` prevents an older `0.9.0` binary from mistakenly restoring a stale daily copy (`upgrade.rs:52-57`), while keeping full manual downgrade intact under Principle 6.
4. **Fence-preserving `brain.db` restore**: When `brain.db` is restored from `brain-copies/`, `restore` clears `vaults.shared_folder = NULL`, writes `restored.gap`, and salvages readable privacy fences (`session_skips`, `session_tombstones`, `session_buried`, `person_facts WHERE state = 'declined'`, and `session_meta` `switch = 'off'` / `paused = '1'`) from the set-aside unreadable `brain.db.unreadable-<sec>` file before sealing. Whenever `restored.gap` is non-empty and **either** `brain.db` was missing outright (no set-aside file exists to salvage fences from) **or** the set-aside file's fences could not be read cleanly, `session_meta.paused` fails closed to `'1'` with a notice so deleted or skipped sessions from on-disk JSONL are never re-imported silently.

### Ruling 7: File-Existence Call Sites Replaced

1. `Sessions::open_existing` (`crates/brain-index/src/sessions.rs:173-184`, `crates/brain/src/sessions/mod.rs:148-156`, `crates/brain/src/hours_lines.rs:204-209`): checks `brain.session_meta` `key = 'switch'` (`None` when never switched on) instead of `transcripts.db` file existence.
2. Session reset (`crates/brain/src/sessions/mod.rs:1007-1037`): snapshots session rows to `transcripts-set-aside-<day>.db`, then deletes session tables in `brain.db` and `cache.db` + `forget_wal` instead of moving the shared `.db` file.
3. `brain_reflex::prune` and `purge` (`crates/brain-reflex/src/lib.rs:140-186`): keeps `traces.exists()` for external `traces.db`, and uses `db::open_existing` on `cache.db` for `reflex_verdicts`.

### Ruling 8: `brain-repo-rules` Database Ceiling and `eval-search.py`

1. Add `only_brain_and_cache_databases_open` to `crates/brain-repo-rules/tests/rules.rs`: asserts that in non-test code across `crates/*/src/**/*.rs`, every `db::open`, `db::open_existing`, `db::open_current`, and `db::attach` call targets `files::BRAIN` or `files::CACHE` (allowing derived `.building`, `.v<n>`, `<n>.<day>.db` copies, `.unreadable-<sec>`, `transcripts-set-aside-<day>.db`, the single external `omit_agent_trace::Store::open` `TRACES` constant, and `db::open_read_only` opens of legacy or third-party databases in `upgrade.rs`, `hours_bridge.rs:251-256`, and external source readers).
2. Update `scripts/eval-search.py:96-108` in the Phase 0 PR to copy and path-rebind `brain.db` and `cache.db` alongside legacy `store.db`, `index-2.db`, and `index.db`.

### Ruling 9: Amendments to Earlier Specs

Phase 0 explicitly amends file-name clauses in three specs:
1. `docs/specs/2026-11-30-own-store.md` (`:37, :43, :279`): `store.db` / `store-copies/` / `store.made` become `brain.db` / `brain-copies/` / `brain.made`; `index-2.db` becomes `cache.db`; downgrade uses `legacy-pre-brain-db/`.
2. `docs/omit/specs/2026-12-07-brain-hours-design.md` (`:80-81`): `hours` tables live in `brain.db` (`"hours"` migration namespace); `hours` and `clients` tools touch only those tables; `screen_text_never_leaves` asserts the canary is absent from `brain.db` and `cache.db`.
3. `docs/omit/specs/2026-12-08-people-profiles-design.md` (`:142`): Slice 1 migrations target `brain.db` (`"store"` namespace) and `cache.db` (`"index"` namespace).

## Proof Required Before Merge

1. **Automated tests (`crates/brain-index/tests/` and `crates/brain/tests/`)**:
   - Fresh install creates only `brain.db` and `cache.db` as brain-owned SQLite databases (plus `traces.db` only when tracing runs).
   - Released-schema upgrade fixtures for `0.6.0` (`index.db`), `0.8.0` (`store.db` + migration-1 `transcripts.db`, no `hours.db`), and `0.9.0` (all 7 files populated, including all `meta` switches) upgrade with 100% row-count and SHA-256 content-hash parity, preserve vectors without re-embedding, write `brain-copies/1.<today>.db` immediately, and archive legacy files into `legacy-pre-brain-db/`.
   - Deterministic `abort_at(...)` crash recovery at every boundary (`brain-built`, `brain-sealed`, `cache-sealed`, mid-archive) converges cleanly on next start.
   - Mixed-version recorded run: an installed `0.9.0` binary executed against an upgraded scratch home does not restore stale `store-copies/`, and any stray file created by an un-restarted `0.9.0` process is archived without overwriting `legacy-pre-brain-db/`.
   - Raw-byte delete and restore fence proofs: `brain transcripts` delete/skip leaves zero target bytes across `cache.db`, `brain.db`, and `brain-copies/*.db`; `brain.db` restore salvages privacy fences from a set-aside corrupt file, and fails closed (`session_meta.paused = '1'`) both when the set-aside file's fences are unreadable and when `brain.db` is missing outright.
   - Per-namespace `Newer` and positional backfill tests: opening a legacy `meta.schema_version = k` file backfills `k` IDs without re-running DDL; `brain-index` opens a `brain.db` containing `"hours"` migrations cleanly while refusing unknown `"store"` migrations; a `0.9.0` version-reader fixture refuses any post-Phase-0 file.
   - `rm cache.db` + `brain index` leaves `brain.db` bytes unchanged, restores 100% of vault search hits and still-on-disk session JSONL files, and demonstrates the documented loss of aged exchanges whose source JSONL was already deleted.
2. **Live scratch rehearsal on an isolated copy of a 14,000-note vault (isolated scratch `HOME` and `BRAIN_HOME`, never touching any live vault or data folder)**:
   - Content hashes match 1:1 across all migrated tables and `meta` settings.
   - `scripts/eval-search.py` over `brain-search-test-set.jsonl` produces byte-identical hits and scores before and after, and search latency shows zero `fsync` regression.
