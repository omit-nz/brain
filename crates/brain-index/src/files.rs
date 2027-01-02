//! The names of brain's record files in its data folder.

/// What brain was told and what it keeps, a namespace for each part: never rebuilt.
pub const BRAIN: &str = "brain.db";
/// What brain can make again or lose: the vault's index, past sessions' words, hook verdicts.
pub const CACHE: &str = "cache.db";
/// `BRAIN`'s daily copies.
pub const BRAIN_COPIES: &str = "brain-copies";
/// Says `BRAIN` was made here once, so a missing one is restored from its copies, not built anew.
pub const BRAIN_MADE: &str = "brain.made";
/// There while a fence of `BRAIN`'s may be missing from its copy in `CACHE`, which is then not
/// trusted to hold them all.
pub const MIRROR_OWED: &str = "mirror.owed";
/// Team sync's state, in a file of its own so a release before it keeps working on the folder.
pub const SYNC: &str = "sync.db";
/// Where the stores of a release before `BRAIN` are kept once folded into it, never deleted.
pub const LEGACY_ARCHIVE: &str = "legacy-pre-brain-db";
/// The store of a release before `BRAIN`'s: a writer's start makes nothing over it.
pub const STORE: &str = "store.db";
/// The index of a release before the store, read once by the upgrade.
pub const OLD_INDEX: &str = "index.db";
/// `STORE`'s daily copies, from a release before `BRAIN`'s.
pub const COPIES: &str = "store-copies";
/// Said a store was made here, in a release before `BRAIN`'s.
pub const MADE: &str = "store.made";
/// What brain knows of clients, projects and placed hour spans: never rebuilt.
pub const HOURS: &str = "hours.db";
/// The hours record's daily copies.
pub const HOURS_COPIES: &str = "hours-copies";
/// Says an hours record was made here once, so a missing one is restored from its copies, not built anew.
pub const HOURS_MADE: &str = "hours.made";
/// The past sessions of a release before `BRAIN`: the switch, what was deleted, and the words.
pub const TRANSCRIPTS: &str = "transcripts.db";
/// The activity record of a release before `BRAIN`.
pub const ACTIVITY: &str = "activity.db";
/// The hook verdicts of a release before `BRAIN`.
pub const VERDICTS: &str = "verdicts.db";
/// The index of a release before `BRAIN`, after `OLD_INDEX`.
pub const INDEX_2: &str = "index-2.db";
/// The names under which a release before `BRAIN` kept what cannot be made again.
pub const TRUTH: [&str; 4] = [STORE, HOURS, TRANSCRIPTS, ACTIVITY];
/// Held by the one process that writes the store and the index.
pub const WRITER_LOCK: &str = "writer.lock";
/// Held by the daemon alone, for as long as it runs, serving or not.
pub const DAEMON_LOCK: &str = "daemon.lock";
/// Held by the daemon from a start that failed, or that waits for its notes folder, until one goes
/// through. Always empty, made as the daemon takes its own lock, and left there.
pub const START_RETRY_LOCK: &str = "start-retry.lock";
/// Why the daemon has not started, for `brain status` and no AI: it can name a file of the person's.
/// Read only while `START_RETRY_LOCK` is held, and gone once a start goes through.
pub const START_RETRY_WHY: &str = "start-retry.txt";
/// The process id of the last daemon that opened the store, or started to wait for setup, which
/// `brain take-over` waits for.
pub const DAEMON_UP: &str = "daemon.up";
/// Held by `brain take-over` while it runs, so that two never start a daemon each.
pub const TAKE_OVER_LOCK: &str = "take-over.lock";

/// The folder of what brain records of the screen.
pub const SCREEN_DIR: &str = "screen";
/// The screen record, keyed: segments and stretches.
pub const SCREEN: &str = "screen/screen.db";
/// Held while the screen record's first key is made.
pub const SCREEN_KEY_LOCK: &str = "screen/key.lock";
/// Held by `brain-tray` while it shows that capture is on.
pub const TRAY_LOCK: &str = "tray.lock";

/// Where the look before an upgrade rolls back a copy of a record a cut write left a journal
/// beside. There only while it looks.
pub const LOOK_COPIES: &str = "look-copies";

/// The name `file` is built under before it is put in place whole.
pub fn building(file: &str) -> String {
    format!("{file}.building")
}
