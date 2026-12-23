//! The one door to the screen store, `files::SCREEN`: no other file names it. The port's store,
//! without its text, link, client and change tables, keyed from the system's secret store.

use anyhow::{Context, bail};
use brain_index::db::{self, Migrations};
use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, create_dir_private};
use brain_platform::screen::normalise_host;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use zeroize::Zeroizing;

use crate::hours::{self, Closed, Older, ToHours};
use crate::keys::Keys;
use crate::scrub::{scrub_title, scrub_url};
use crate::types::{Kind, Never, NewSegment};
use brain_hours::countable;

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "screen",
    steps: &[
        (
            "0001_screen",
            include_str!("../migrations/screen/0001_screen.sql"),
        ),
        (
            "0002_moved_kind",
            include_str!("../migrations/screen/0002_moved_kind.sql"),
        ),
        (
            "0003_segment_ids",
            include_str!("../migrations/screen/0003_segment_ids.sql"),
        ),
    ],
};

/// What brain keeps of what was on screen. Nothing here returns a title, an address or an app name
/// of a segment to its caller: segments are written, and read by no door.
pub struct Store {
    conn: Connection,
}

/// The longest a still open segment is taken to have run when a delete must end it: a stretch's
/// segment runs 15 minutes at most, and a row a crash left open holds no later sample.
const OPEN_LONGEST_S: i64 = 15 * 60;

impl Store {
    /// Opens the store in the data folder of `dirs`, under its key in `keys`. The first open makes
    /// the key and keeps it before the file is made; a key that cannot be read, or a store whose
    /// key is gone, opens nothing and makes no file.
    pub fn open(dirs: &Dirs, keys: &impl Keys) -> anyhow::Result<Store> {
        let path = dirs.data.join(files::SCREEN);
        let key = match load(keys)? {
            Some(key) => key,
            None => first_key(dirs, keys)?,
        };
        let conn = db::open_keyed(&path, MIGRATIONS, &key)?;
        Ok(Store { conn })
    }

    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM screen_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()
    }

    pub fn set_setting(&self, key: &str, v: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO screen_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, v],
        )?;
        Ok(())
    }

    /// Whether the person said yes to capture. A setting that cannot be read is off.
    pub fn enabled(&self) -> bool {
        matches!(self.setting("enabled"), Ok(Some(v)) if v == "1")
    }

    pub fn set_enabled(&self, on: bool) -> rusqlite::Result<()> {
        self.set_setting("enabled", if on { "1" } else { "0" })
    }

    pub fn pause(&self, now: i64, until: i64, reason: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (?1, ?2, ?3)",
            params![now, until, reason],
        )?;
        Ok(())
    }

    pub fn resume(&self, now: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_pauses SET ended_at = ?1
             WHERE started_at <= ?1 AND (ended_at IS NULL OR ended_at > ?1)",
            [now],
        )?;
        Ok(())
    }

    /// An unreadable store counts as paused: nothing is written on a doubt.
    pub fn paused(&self, now: i64) -> bool {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM screen_pauses
                 WHERE started_at <= ?1 AND (ended_at IS NULL OR ended_at > ?1))",
                [now],
                |r| r.get(0),
            )
            .unwrap_or(true)
    }

    pub fn paused_until(&self, now: i64) -> rusqlite::Result<Option<i64>> {
        self.conn.query_row(
            "SELECT max(ended_at) FROM screen_pauses
             WHERE started_at <= ?1 AND ended_at > ?1",
            [now],
            |r| r.get(0),
        )
    }

    /// Writes a segment, its title and address scrubbed first, and gives its id.
    pub fn open_segment(&self, s: &NewSegment) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO screen_segments (bundle_id, title, url, started_at, private, stretch_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                s.bundle_id,
                scrub_title(&s.title),
                scrub_url(&s.url),
                s.started_at,
                s.private,
                s.stretch_id
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Closes segment `id` at `ended_at` and places its time by the rules; brain's own capture
    /// counts hours from its first closed segment on. The end is kept only once the hours are
    /// placed, and the store is held from the start, so a delete waits for the close and then
    /// finds its spans; a placement that fails leaves the segment open for the next close to try
    /// again. A segment already closed, or gone, is left. How many spans were placed on a client.
    pub fn close_segment(
        &self,
        id: i64,
        ended_at: i64,
        to: &ToHours,
        now_ms: i64,
    ) -> anyhow::Result<u32> {
        let tx = self.write()?;
        let changed = tx.execute(
            "UPDATE screen_segments SET ended_at = max(?2, started_at)
             WHERE id = ?1 AND ended_at IS NULL",
            [id, ended_at],
        )?;
        if changed == 0 {
            return Ok(0);
        }
        let seg = self.closed(id)?.context("the segment just closed")?;
        // The hours store is another file: its change commits first, and a failure before this
        // one commits leaves the segment open. Closing it again writes the same keys, so a span
        // is never placed twice.
        let placed = hours::placed(to, id, &seg, now_ms)?;
        tx.commit()?;
        Ok(placed)
    }

    /// Moves in one closed row of the older capture's file, kept in `history_moved` by its id
    /// there. It keeps the id the bridge keyed its hours by and the kind that file gave its app,
    /// and its time is placed as the bridge placed it, so a row the bridge counted is counted
    /// once; its time after brain's own capture took over is not counted, since that time is
    /// brain's own, and a row the bridge would not count is moved and counts nothing. A row moved
    /// before is not moved again, though its segment was deleted since. Whether it was moved now.
    pub fn move_in(
        &self,
        older: &Older,
        s: &NewSegment,
        ended_at: i64,
        to: &ToHours,
        now_ms: i64,
    ) -> anyhow::Result<bool> {
        let tx = self.write()?;
        let new = tx.execute(
            "INSERT OR IGNORE INTO history_moved (source_id) VALUES (?1)",
            [older.source_id],
        )?;
        if new == 0 {
            return Ok(false);
        }
        let id = self.open_segment(s)?;
        tx.execute(
            "UPDATE screen_segments SET ended_at = max(?2, started_at), moved_uid = ?3,
                 moved_kind = ?4
             WHERE id = ?1",
            params![id, ended_at, older.uid, older.kind.as_str()],
        )?;
        let seg = self.closed(id)?.context("the row just moved in")?;
        // Two files, written in this order: the hours commit first, then the row and its
        // `history_moved` mark. A failure in the hours leaves nothing moved; a failure after
        // them leaves the row unmarked, and moving it again writes the same keys, so its time is
        // counted once either way.
        hours::placed(to, id, &seg, now_ms)?;
        tx.commit()?;
        Ok(true)
    }

    /// Places again the closed segments that ended in the day before the last placing, under the
    /// keys they were placed by: a turn the sessions read after a close still decides its piece.
    /// Every closed segment is placed again when the directory or the terminals changed since, so
    /// a client added later claims its time, and after hours were off, so nothing closed or moved
    /// in meanwhile is lost. It runs in bounded batches, so no writer of the hours store waits
    /// for more than one. Nothing while hours are off. The capture job is to call it hourly, as
    /// the daemon runs the bridge. How many spans were placed on a client.
    pub fn place_again(&self, to: &ToHours, now_ms: i64) -> anyhow::Result<u32> {
        let list = |from: i64| -> anyhow::Result<Vec<i64>> {
            // Brain's own first, so the takeover is the earliest before a moved row is cut at it.
            let ids = self
                .conn
                .prepare(
                    "SELECT id FROM screen_segments WHERE ended_at IS NOT NULL AND ended_at >= ?1
                     ORDER BY moved_uid IS NOT NULL, started_at",
                )?
                .query_map([from], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(ids)
        };
        // One deleted since the list was read is gone, and its time is kept out.
        let one = |id: i64| match self.closed(id)? {
            Some(seg) => hours::placed(to, id, &seg, now_ms),
            None => Ok(0),
        };
        hours::again(to, now_ms, list, one)
    }

    /// Deletes every segment that holds time in `start..end`, one dated after now included, and
    /// takes that time out of every span of weeks still open, in the hours record and its daily
    /// copies, the person's own moves and imports too; a reviewed week keeps what the person said
    /// was right. The time up to now is kept as taken back, so no reading places in it again,
    /// and time still to come is read as it happens. A segment from before the range that reaches
    /// into it is ended at its start, after the cut, and placed, so its time before the range
    /// stays counted even if undecided, or by a full placing owed when its signals cannot be
    /// read, since a delete needs nothing they say; one still open ends earlier at brain's own
    /// next segment or `OPEN_LONGEST_S` after its start, and is left when it began by now and the
    /// range has not begun; a moved row `countable` refuses goes.
    /// Time after the range of a segment that reaches past it is lost from the store, as is a
    /// still open one's up to its next close. The store is held first, so a close placing
    /// meanwhile is waited for and its spans are found, and a failure in the record leaves the
    /// segments and the copies. Those after the segments commit are returned together once every
    /// later step has run: the segments are gone and the record is cut up to now, but a copy
    /// that failed, or a span still to come placed again meanwhile, may still hold some of the
    /// range, and running the delete again cuts it. A placing it failed to owe a second time
    /// stays unowed, so a run begun between the two commits may keep a mark that missed an open
    /// row, until the directory or the terminals change. How many segments went.
    pub fn forget(&self, start: i64, end: i64, to: &ToHours, now_ms: i64) -> anyhow::Result<usize> {
        let now = now_ms.div_euclid(1000);
        if start >= end {
            return Ok(0);
        }
        let tx = self.write()?;
        // Each row across the start: id, start, end, its id in the older capture's file if moved
        // in, brain's own next start.
        type Across = (i64, i64, Option<i64>, Option<String>, Option<i64>);
        let across: Vec<Across> = self
            .conn
            .prepare(
                "SELECT id, started_at, ended_at, moved_uid,
                     (SELECT min(n.started_at) FROM screen_segments n
                      WHERE n.started_at > s.started_at AND n.moved_uid IS NULL)
                 FROM screen_segments s
                 WHERE started_at < ?1 AND (ended_at IS NULL OR ended_at > ?1)",
            )?
            .query_map([start], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        // The keys of the rows this delete ends or takes that ended after now: a run's batch
        // between the two commits reads them as they were and may place their time to come.
        let mut taken = Vec::new();
        let mut kept = Vec::new();
        for (id, began, ended, uid, next) in across {
            let at = match ended {
                Some(ended) if uid.is_some() && !countable(began, ended, now) => continue,
                Some(_) => start,
                // An open row's end is not known yet when the range has not begun.
                None if start >= now && began <= now => continue,
                None => start.min(next.unwrap_or(start)).min(began + OPEN_LONGEST_S),
            };
            tx.execute(
                "UPDATE screen_segments SET ended_at = ?2 WHERE id = ?1",
                [id, at],
            )?;
            kept.push(id);
            if ended.is_some_and(|ended| ended > now) {
                taken.push(hours::keys_of(id, uid.as_deref()));
            }
        }
        let gone: Vec<(i64, Option<String>, Option<i64>)> = tx
            .prepare(
                "DELETE FROM screen_segments
                 WHERE started_at < ?2 AND (ended_at > ?1 OR started_at >= ?1)
                 RETURNING id, moved_uid, ended_at",
            )?
            .query_map([start, end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let after = gone
            .iter()
            .filter(|(.., ended)| ended.is_some_and(|ended| ended > now));
        taken.extend(after.map(|(id, uid, _)| hours::keys_of(*id, uid.as_deref())));
        let ms = (start.saturating_mul(1000), end.saturating_mul(1000));
        let owed = to.hours.transaction(|| {
            to.hours.forget_here(ms.0, ms.1, now_ms)?;
            let mut owed = false;
            for &id in &kept {
                let seg = self.closed(id)?.context("the segment just ended")?;
                owed |= hours::placed_or_owed(to, id, &seg, now_ms)?;
            }
            Ok(owed)
        })?;
        tx.commit()?;
        // Again, in one change: what a run's batch between the two commits placed of the rows
        // taken, which no kept range covers. Before the copies, so a copy made meanwhile has it
        // cut too; it waits for the hours only when a row taken ended after now.
        let later = to.hours.forget_keys(&taken, ms.0.max(now_ms), ms.1);
        // The copies only once both changes have committed, so a failure before leaves them be,
        // and before the wait below, so a stop in it leaves at most a mark.
        let copies = to.hours.forget_in_copies(ms.0, ms.1, now_ms);
        // Again, in one change: the placing owed, since a run begun between the commits read an
        // open row not yet closed, and would mark it done though it missed that row.
        let again = match owed {
            true => to.hours.transaction(|| hours::owe(to.hours)),
            false => Ok(()),
        };
        // Every failure is told, since running the delete again mends some and not others.
        let failed: Vec<String> = [later, copies, again]
            .into_iter()
            .filter_map(Result::err)
            .map(|e| format!("{e:#}"))
            .collect();
        anyhow::ensure!(failed.is_empty(), "{}", failed.join("; and "));
        Ok(gone.len())
    }

    /// A change that holds the store's write from its start, waiting for one under way.
    fn write(&self) -> rusqlite::Result<Transaction<'_>> {
        Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)
    }

    /// A closed segment, read for placing its hours only; none when it is gone or open.
    fn closed(&self, id: i64) -> rusqlite::Result<Option<Closed>> {
        self.conn
            .query_row(
                "SELECT bundle_id, title, url, started_at, ended_at, private, moved_uid, moved_kind
                 FROM screen_segments WHERE id = ?1 AND ended_at IS NOT NULL",
                [id],
                |r| {
                    Ok(Closed {
                        bundle_id: r.get(0)?,
                        title: r.get(1)?,
                        url: r.get(2)?,
                        started_at: r.get(3)?,
                        ended_at: r.get(4)?,
                        private: r.get(5)?,
                        moved_uid: r.get(6)?,
                        moved_kind: r.get(7)?,
                    })
                },
            )
            .optional()
    }

    /// Adds `row` to the never list, or writes its names again. A site is kept as its domain.
    pub fn set_never(&self, row: &Never) -> anyhow::Result<()> {
        let key = never_key(row.kind, &row.key)?;
        self.conn.execute(
            "INSERT INTO never (kind, key, names) VALUES (?1, ?2, ?3)
             ON CONFLICT (kind, key) DO UPDATE SET names = excluded.names",
            params![row.kind.as_str(), key, serde_json::to_string(&row.names)?],
        )?;
        Ok(())
    }

    /// Takes `key` of `kind` off the never list; whether it was on it.
    pub fn remove_never(&self, kind: Kind, key: &str) -> anyhow::Result<bool> {
        let key = never_key(kind, key)?;
        let n = self.conn.execute(
            "DELETE FROM never WHERE kind = ?1 AND key = ?2",
            params![kind.as_str(), key],
        )?;
        Ok(n > 0)
    }

    /// The never list, by kind and key. A row that does not read is an error, never a shorter list.
    pub fn never(&self) -> anyhow::Result<Vec<Never>> {
        let mut st = self.conn.prepare("SELECT kind, key, names FROM never")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, key, names) = row?;
            let kind = Kind::parse(&kind).with_context(|| format!("a never row of kind {kind}"))?;
            let names = serde_json::from_str(&names).context("a never row's names")?;
            out.push(Never { kind, key, names });
        }
        out.sort_by(|a, b| (a.kind, &a.key).cmp(&(b.kind, &b.key)));
        Ok(out)
    }

    /// The catalogue's sensitive entries the person turned on: [`Kind::App`] with an app id,
    /// [`Kind::Site`] with a host. A row that does not read is an error, never a shorter list.
    pub fn sensitive_on(&self) -> anyhow::Result<Vec<(Kind, String)>> {
        let mut st = self.conn.prepare("SELECT kind, key FROM sensitive_on")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, key) = row?;
            let kind =
                Kind::parse(&kind).with_context(|| format!("a sensitive entry of kind {kind}"))?;
            out.push((kind, key));
        }
        out.sort();
        Ok(out)
    }
}

fn load(keys: &impl Keys) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
    keys.load()
        .context("reading the screen store's key from the system's secret store")
}

/// The key of a store with none yet: made and kept before the file is, under a lock, so a second
/// first open reads the key the first kept rather than keeping its own over it.
fn first_key(dirs: &Dirs, keys: &impl Keys) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    create_dir_private(&dirs.data.join(files::SCREEN_DIR))?;
    let _lock =
        Lock::acquire(&dirs.data.join(files::SCREEN_KEY_LOCK)).context("locking the screen key")?;
    if let Some(key) = load(keys)? {
        return Ok(key);
    }
    let path = dirs.data.join(files::SCREEN);
    if path
        .try_exists()
        .with_context(|| format!("looking for {}", path.display()))?
    {
        bail!(
            "{} is there but its key is gone from the system's secret store",
            path.display()
        );
    }
    let mut key = Zeroizing::new(vec![0; 32]);
    getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("no randomness for a key: {e}"))?;
    keys.store(&key)
        .context("keeping the screen store's key in the system's secret store")?;
    Ok(key)
}

fn never_key(kind: Kind, key: &str) -> anyhow::Result<String> {
    // A site written as its hosts, `*.bank.example` or `.bank.example`, is its domain: a rule
    // covers the hosts under it.
    let key = match kind {
        Kind::Site => {
            let key = key.trim();
            let key = key.strip_prefix('*').unwrap_or(key);
            normalise_host(key.strip_prefix('.').unwrap_or(key))
        }
        _ => key.trim().to_string(),
    };
    // A site is its domain alone: an address, a path or a wildcard would match no host.
    let not_a_domain = !key.contains('.') || key.contains(['/', '?', '#', '@', ' ', '*']);
    if key.is_empty() || (kind == Kind::Site && not_a_domain) {
        bail!("{key:?} names no {}", kind.as_str());
    }
    Ok(key)
}
