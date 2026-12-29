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

mod forget;

pub use forget::{LONGEST_SECS, SAMPLE_SECS};

pub const MIGRATIONS: &Migrations = &Migrations {
    namespace: "screen",
    steps: &[(
        "0001_screen",
        include_str!("../migrations/screen/0001_screen.sql"),
    )],
};

/// What brain keeps of what was on screen. Nothing here returns a title, an address or an app name
/// of a segment to its caller: segments are written, and read by no door.
///
/// Times are seconds since 1970, as `Timestamp::as_second` gives them. A time too large to be one
/// (a millisecond time is) is refused with `SQLITE_RANGE`, and `paused` answers yes to it.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens the store in the data folder of `dirs`, under its key in `keys`. The first open makes
    /// the key and keeps it before the file is made; a key that cannot be read, or a store whose
    /// key is gone, opens nothing and makes no file. Before the file is first made its folder is
    /// kept out of backups, so the file and every WAL made beside it later are covered.
    pub fn open(dirs: &Dirs, keys: &impl Keys) -> anyhow::Result<Store> {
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
        // The keyed open is `Normal`, to make no migration copy. What the person turned off or
        // listed must still be on disk when the write returns.
        conn.pragma_update(None, "synchronous", "FULL")?;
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

    /// A pause that ends before it starts, as a length passed for its end would, is refused.
    pub fn pause(&self, now: i64, until: i64, reason: &str) -> rusqlite::Result<()> {
        if until <= now {
            return Err(range(format!(
                "a pause to {until} ends before it starts at {now}"
            )));
        }
        self.conn.execute(
            "INSERT INTO screen_pauses (started_at, ended_at, reason) VALUES (?1, ?2, ?3)",
            params![seconds(now)?, seconds(until)?, reason],
        )?;
        Ok(())
    }

    pub fn resume(&self, now: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_pauses SET ended_at = ?1
             WHERE ended_at IS NULL OR ended_at > ?1",
            [seconds(now)?],
        )?;
        Ok(())
    }

    /// An unreadable store, or a time that is not in seconds, counts as paused: nothing is
    /// written on a doubt.
    pub fn paused(&self, now: i64) -> bool {
        seconds(now)
            .and_then(|now| {
                self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM screen_pauses
                     WHERE ended_at IS NULL OR ended_at > ?1)",
                    [now],
                    |r| r.get(0),
                )
            })
            .unwrap_or(true)
    }

    pub fn paused_until(&self, now: i64) -> rusqlite::Result<Option<i64>> {
        self.conn.query_row(
            "SELECT max(ended_at) FROM screen_pauses
             WHERE ended_at > ?1",
            [seconds(now)?],
            |r| r.get(0),
        )
    }

    /// Writes a segment, its title and address scrubbed first, and gives its id. A private one
    /// keeps neither.
    pub fn open_segment(&self, s: &NewSegment) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO screen_segments (bundle_id, title, url, started_at, private, stretch_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                s.bundle_id,
                if s.private {
                    String::new()
                } else {
                    scrub_title(&s.title)
                },
                if s.private {
                    String::new()
                } else {
                    scrub_url(&s.url)
                },
                seconds(s.started_at)?,
                s.private,
                s.stretch_id
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn close_segment(&self, id: i64, ended_at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_segments SET ended_at = max(started_at, ?2) WHERE id = ?1",
            [id, seconds(ended_at)?],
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
            // Not serde's own error, which quotes what it could not read.
            let names = serde_json::from_str(&names)
                .map_err(|_| anyhow::anyhow!("a never row's names do not read"))?;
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
        // A person lands here when the data folder moves or is copied to another computer, as
        // the key is kept for one folder on one computer. The way out is the commands task's
        // `brain screen off --delete`, which removes the store without opening it, so needs no
        // key; nothing here deletes it.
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

/// The last second of the year 9999: no time in seconds the store keeps is past it, and every
/// millisecond time of this century is.
const LAST_SECOND: i64 = 253_402_300_799;

/// `t`, if it reads as seconds since 1970.
fn seconds(t: i64) -> rusqlite::Result<i64> {
    if (0..=LAST_SECOND).contains(&t) {
        Ok(t)
    } else {
        Err(range(format!("{t} is not a time in seconds since 1970")))
    }
}

fn range(why: String) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_RANGE),
        Some(why),
    )
}

/// A key the never list can match: a site is a whole IPv6 address or a domain, its labels of
/// ASCII letters, digits, `-` and `_` joined by single dots, and a name outside ASCII is kept in
/// its `xn--` form.
fn never_key(kind: Kind, key: &str) -> anyhow::Result<String> {
    // A site written as its hosts, `*.bank.example` or `.bank.example`, is its domain: a rule
    // covers the hosts under it.
    let key = match kind {
        Kind::Site => {
            let key = key.trim();
            let domain = key.strip_prefix("*.").or_else(|| key.strip_prefix('.'));
            normalise_host(domain.unwrap_or(key))
        }
        _ => key.trim().to_string(),
    };
    // A whole IPv6 address is a site too, in the form `normalise_host` gives a browser's host.
    let ipv6 = key.parse::<std::net::Ipv6Addr>().is_ok();
    if key.is_empty() || (kind == Kind::Site && !is_domain(&key) && !ipv6) {
        // Not the key itself: a pasted address can hold a password or a token.
        bail!("that names no {}", kind.as_str());
    }
    Ok(key)
}

/// A name whose last label is a number is an IPv4 address, and is kept only whole: a browser
/// reads `192.168.1` as `192.168.0.1`, so a rule of part of one would gate nothing.
fn is_domain(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    // A browser reads a last label of digits, or `0x` and hex digits, as a number.
    let numeric = labels.last().is_some_and(|l| {
        l.strip_prefix("0x")
            .map_or(l.bytes().all(|b| b.is_ascii_digit()), |hex| {
                hex.bytes().all(|b| b.is_ascii_hexdigit())
            })
    });
    labels.len() > 1
        && (!numeric || host.parse::<std::net::Ipv4Addr>().is_ok())
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;
    impl Keys for Fixed {
        fn load(&self) -> std::io::Result<Option<Zeroizing<Vec<u8>>>> {
            Ok(Some(Zeroizing::new(vec![7; 32])))
        }
        fn store(&self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The never list and pauses cannot be read again from anywhere else.
    #[test]
    fn a_write_is_on_disk_before_it_returns() {
        let home = tempfile::tempdir().unwrap();
        let store = Store::open(&Dirs::from_home(home.path()), &Fixed).unwrap();
        let synchronous: i64 = store
            .conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(synchronous, 2, "FULL");
    }
}
