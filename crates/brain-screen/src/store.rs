//! The one door to the screen store, `files::SCREEN`: no other file names it. The port's store,
//! without its text, link, client and change tables, keyed from the system's secret store.

use anyhow::{Context, bail};
use brain_index::db::{self, Migrations};
use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, create_dir_private, exclude_from_backup};
use brain_platform::screen::normalise_host;
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use crate::keys::Keys;
use crate::scrub::{scrub_title, scrub_url};
use crate::types::{Kind, Never, NewSegment};

mod capture;
mod forget;

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "screen",
    steps: &[
        (
            "0001_screen",
            include_str!("../migrations/screen/0001_screen.sql"),
        ),
        (
            "0002_capture",
            include_str!("../migrations/screen/0002_capture.sql"),
        ),
    ],
};

/// What brain keeps of what was on screen. Nothing here returns a title, an address or an app name
/// of a segment to its caller: segments are written, and read by no door.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Whether the store was ever made in the data folder of `dirs`. A door that only reads asks
    /// first, since an open makes the key and the file.
    pub fn exists(dirs: &Dirs) -> bool {
        dirs.data.join(files::SCREEN).is_file()
    }

    /// Opens the store in the data folder of `dirs`, under its key in `keys`. The first open makes
    /// the key and keeps it before the file is made; a key that cannot be read, or a store whose
    /// key is gone, opens nothing and makes no file. Before the file is first made its folder is
    /// kept out of backups, so the file and every WAL made beside it later are covered.
    pub fn open(dirs: &Dirs, keys: &(impl Keys + ?Sized)) -> anyhow::Result<Store> {
        let path = dirs.data.join(files::SCREEN);
        let key = match load(keys)? {
            Some(key) => key,
            None => first_key(dirs, keys)?,
        };
        if !path
            .try_exists()
            .with_context(|| format!("looking for {}", path.display()))?
        {
            let dir = dirs.data.join(files::SCREEN_DIR);
            create_dir_private(&dir)?;
            exclude_from_backup(&dir)
                .with_context(|| format!("keeping {} out of backups", dir.display()))?;
        }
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

    pub fn close_segment(&self, id: i64, ended_at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_segments SET ended_at = ?2 WHERE id = ?1",
            [id, ended_at],
        )?;
        Ok(())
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

fn load(keys: &(impl Keys + ?Sized)) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
    keys.load()
        .context("reading the screen store's key from the system's secret store")
}

/// The key of a store with none yet: made and kept before the file is, under a lock, so a second
/// first open reads the key the first kept rather than keeping its own over it.
fn first_key(dirs: &Dirs, keys: &(impl Keys + ?Sized)) -> anyhow::Result<Zeroizing<Vec<u8>>> {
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
