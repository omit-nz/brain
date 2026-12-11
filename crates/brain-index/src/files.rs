//! The names of brain's record files in its data folder.

/// What brain was told and what it keeps, a namespace for each part: never rebuilt.
pub const BRAIN: &str = "brain.db";
/// What brain can make again or lose: the vault's index, past sessions' words, hook verdicts.
pub const CACHE: &str = "cache.db";
/// `BRAIN`'s daily copies.
pub const BRAIN_COPIES: &str = "brain-copies";
/// Says `BRAIN` was made here once, so a missing one is restored from its copies, not built anew.
pub const BRAIN_MADE: &str = "brain.made";
/// Where the stores of a release before `BRAIN` are kept once folded into it, never deleted.
pub const LEGACY_ARCHIVE: &str = "legacy-pre-brain-db";
/// What brain was told and what it found: never rebuilt.
pub const STORE: &str = "store.db";
/// What the files say, keyed by record id: rebuilt from the vault and the store.
pub const INDEX: &str = "index-2.db";
/// The index of a release before the store, read once by the upgrade.
pub const OLD_INDEX: &str = "index.db";
/// The store's daily copies.
pub const COPIES: &str = "store-copies";
/// Says a store was made here once, so a missing one is restored from its copies, not built anew.
pub const MADE: &str = "store.made";
/// What brain knows of clients, projects and placed hour spans: never rebuilt.
pub const HOURS: &str = "hours.db";
/// The hours record's daily copies.
pub const HOURS_COPIES: &str = "hours-copies";
/// Says an hours record was made here once, so a missing one is restored from its copies, not built anew.
pub const HOURS_MADE: &str = "hours.made";
/// Held by the one process that writes the store and the index.
pub const WRITER_LOCK: &str = "writer.lock";
/// Held by the daemon alone, for as long as it serves.
pub const DAEMON_LOCK: &str = "daemon.lock";

/// The name `file` is built under before it is put in place whole.
pub fn building(file: &str) -> String {
    format!("{file}.building")
}
