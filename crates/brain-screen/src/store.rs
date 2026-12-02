use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use brain_index::db;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::exclude_from_backup;
use brain_platform::screen::{
    AppType, default_domain_enabled, default_for, domain_rule_matches, normalise_host, split_url,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::never::Never;
use crate::types::{AppRow, DomainRow, LinkKind, NewSegment, Purge, Source, Text};

pub const FILE: &str = "screen.db";
pub const MIGRATIONS: &[&str] = &[include_str!("../migrations/0001_screen.sql")];

const CHECKPOINT_RETRIES: u32 = 10;
const CHECKPOINT_PAUSE: Duration = Duration::from_millis(100);

/// The key to the store: 32 bytes the Keychain keeps. Its `Debug` says nothing of them.
#[derive(Clone)]
pub struct Key(pub [u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

/// What brain keeps of what was on screen. Nothing here returns text, a title, a URL or an app
/// name to its caller: the store is written and counted, and read by no one.
pub struct Store {
    conn: Connection,
    dir: PathBuf,
    key: Key,
}

impl Store {
    /// Opens (making it, owner-only and out of backups) the store in `dir`. The file is encrypted
    /// under `key`; a wrong key is an error naming the file.
    pub fn open(dir: &Path, key: &Key) -> anyhow::Result<Store> {
        let path = dir.join(FILE);
        let conn = db::open_keyed(&path, MIGRATIONS, &key.0)?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        exclude_from_backup(dir).with_context(|| format!("marking {}", dir.display()))?;
        Ok(Store {
            conn,
            dir: dir.to_owned(),
            key: key.clone(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// For the crate's own modules, which write in their own transactions.
    #[cfg(test)]
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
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

    /// What brain knows of `bundle_id`: the catalogue's type, and on unless the person switched it
    /// off in `never.json` (or the catalogue starts it off, as it does for password managers).
    pub fn seen_app(&self, bundle_id: &str, name: &str) -> anyhow::Result<AppRow> {
        let d = default_for(bundle_id);
        let enabled = Never::read(&self.dir)?
            .apps
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(bundle_id))
            .map_or(d.enabled, |(_, on)| *on);
        Ok(AppRow {
            bundle_id: bundle_id.to_string(),
            name: name.to_string(),
            app_type: d.app_type,
            chat_kind: d.chat_kind,
            enabled,
            catalogued: d.app_type != AppType::Other,
        })
    }

    pub fn set_app_enabled(&self, bundle_id: &str, enabled: bool) -> anyhow::Result<()> {
        let mut never = Never::read(&self.dir)?;
        never.apps.retain(|k, _| !k.eq_ignore_ascii_case(bundle_id));
        never.apps.insert(bundle_id.to_string(), enabled);
        never.write(&self.dir)
    }

    pub fn domains(&self) -> anyhow::Result<Vec<DomainRow>> {
        Ok(Never::read(&self.dir)?
            .sites
            .into_iter()
            .map(|(domain, enabled)| DomainRow { domain, enabled })
            .collect())
    }

    pub fn set_domain(&self, domain: &str, enabled: bool) -> anyhow::Result<()> {
        let domain = domain_arg(domain)?;
        let mut never = Never::read(&self.dir)?;
        never.sites.insert(domain, enabled);
        never.write(&self.dir)
    }

    pub fn domain_enabled(&self, host: &str) -> anyhow::Result<bool> {
        Ok(domain_on(&self.domains()?, host))
    }

    pub fn open_segment(&self, s: &NewSegment) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO screen_segments
             (uid, device, bundle_id, title, url, started_at, private, company_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                uuid::Uuid::now_v7().to_string(),
                device_id(&self.conn)?,
                s.bundle_id,
                s.title,
                s.url,
                s.started_at,
                s.private,
                s.company_id
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn has_segment(&self, id: i64) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM screen_segments WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )
    }

    pub fn close_segment(&self, id: i64, ended_at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_segments SET ended_at = ?2 WHERE id = ?1",
            [id, ended_at],
        )?;
        Ok(())
    }

    pub fn set_segment_company(&self, id: i64, company_id: Option<&str>) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE screen_segments SET company_id = ?2 WHERE id = ?1",
            params![id, company_id],
        )?;
        Ok(())
    }

    pub fn add_text(
        &self,
        segment_id: i64,
        at: i64,
        text: &str,
        source: Source,
        links: &[(LinkKind, String)],
    ) -> rusqlite::Result<bool> {
        let hash: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let last: Option<String> = tx
            .query_row(
                "SELECT hash FROM screen_text WHERE segment_id = ?1
                 ORDER BY captured_at DESC, id DESC LIMIT 1",
                [segment_id],
                |r| r.get(0),
            )
            .optional()?;
        if last.as_deref() == Some(hash.as_str()) {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO screen_text (uid, device, segment_id, captured_at, text, title, source, hash)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT title FROM screen_segments WHERE id = ?3), ?6, ?7)",
            params![
                uuid::Uuid::now_v7().to_string(),
                device_id(&tx)?,
                segment_id,
                at,
                text,
                Text(source),
                hash
            ],
        )?;
        let text_id = tx.last_insert_rowid();
        for (kind, url) in links {
            tx.execute(
                "INSERT INTO screen_links (text_id, kind, url) VALUES (?1, ?2, ?3)",
                params![text_id, Text(*kind), url],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Seconds of screen time attributed to each company within `[from, to)`, by company id. An
    /// open segment counts to `to` only when it started within a day of it: an older one was left
    /// open by a crash.
    pub fn company_seconds(&self, from: i64, to: i64) -> rusqlite::Result<Vec<(String, i64)>> {
        let mut st = self.conn.prepare(
            "SELECT company_id, SUM(MIN(COALESCE(ended_at, ?2), ?2) - MAX(started_at, ?1))
             FROM screen_segments
             WHERE company_id IS NOT NULL AND started_at < ?2
               AND (ended_at > ?1 OR (ended_at IS NULL AND started_at > ?2 - 86400))
             GROUP BY company_id ORDER BY company_id",
        )?;
        let rows = st.query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    pub fn segment_count(&self) -> rusqlite::Result<i64> {
        self.conn
            .query_row("SELECT count(*) FROM screen_segments", [], |r| r.get(0))
    }

    pub fn delete_app_history(&self, bundle_id: &str) -> rusqlite::Result<Purge> {
        self.deleting(|tx| {
            tx.execute(
                "DELETE FROM screen_segments WHERE lower(bundle_id) = lower(?1)",
                [bundle_id],
            )?;
            Ok(())
        })
    }

    pub fn delete_domain_history(&self, domain: &str) -> anyhow::Result<Purge> {
        let domain = domain_arg(domain)?;
        let domain = domain.as_str();
        Ok(self.deleting(|tx| {
            let mut st = tx.prepare("SELECT id, url FROM screen_segments WHERE url <> ''")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let ids = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut delete = tx.prepare("DELETE FROM screen_segments WHERE id = ?1")?;
            for (id, url) in ids {
                if domain_rule_matches(domain, &split_url(&url).0) {
                    delete.execute([id])?;
                }
            }
            Ok(())
        })?)
    }

    pub fn delete_range(&self, from: i64, to: i64) -> rusqlite::Result<Purge> {
        if from > to {
            return Err(misuse(format!(
                "the range starts at {from}, after its end {to}"
            )));
        }
        self.deleting(|tx| {
            tx.execute(
                "DELETE FROM screen_segments
                 WHERE started_at < ?2 AND (ended_at IS NULL OR ended_at > ?1)",
                [from, to],
            )?;
            Ok(())
        })
    }

    pub fn prune(&self, before: i64) -> rusqlite::Result<Purge> {
        self.deleting(|tx| {
            tx.execute("DELETE FROM screen_text WHERE captured_at < ?1", [before])?;
            Ok(())
        })
    }

    pub fn purge_pending(&self) -> rusqlite::Result<bool> {
        self.conn
            .query_row("SELECT EXISTS (SELECT 1 FROM screen_purges)", [], |r| {
                r.get(0)
            })
    }

    pub fn retry_pending_purge(&self) -> rusqlite::Result<Purge> {
        let upto: i64 =
            self.conn
                .query_row("SELECT COALESCE(max(id), 0) FROM screen_purges", [], |r| {
                    r.get(0)
                })?;
        if upto == 0 {
            return Ok(Purge::Done);
        }
        let purge = self.checkpoint()?;
        if purge == Purge::Done {
            self.conn
                .execute("DELETE FROM screen_purges WHERE id <= ?1", [upto])?;
        }
        Ok(purge)
    }

    fn deleting(
        &self,
        delete: impl FnOnce(&Transaction) -> rusqlite::Result<()>,
    ) -> rusqlite::Result<Purge> {
        self.conn.pragma_update(None, "synchronous", "FULL")?;
        let deleted = (|| {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            delete(&tx)?;
            tx.execute(
                "INSERT INTO screen_purges (requested_at) VALUES (?1)",
                [now_secs()],
            )?;
            tx.commit()
        })();
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        deleted?;
        self.retry_pending_purge()
    }

    fn checkpoint(&self) -> rusqlite::Result<Purge> {
        let conn = db::open_keyed(&self.dir.join(FILE), MIGRATIONS, &self.key.0)
            .map_err(|e| misuse(format!("{e:#}")))?;
        conn.busy_timeout(Duration::ZERO)?;
        let mut retries = 0;
        while checkpoint_busy(&conn)? {
            if retries == CHECKPOINT_RETRIES {
                return Ok(Purge::Pending);
            }
            retries += 1;
            std::thread::sleep(CHECKPOINT_PAUSE);
        }
        Ok(Purge::Done)
    }
}

fn device_id(conn: &Connection) -> rusqlite::Result<String> {
    let fresh = uuid::Uuid::now_v7().to_string();
    conn.execute(
        "INSERT OR IGNORE INTO screen_settings (key, value) VALUES ('device', ?1)",
        [&fresh],
    )?;
    conn.query_row(
        "SELECT value FROM screen_settings WHERE key = 'device'",
        [],
        |r| r.get(0),
    )
}

fn checkpoint_busy(conn: &Connection) -> rusqlite::Result<bool> {
    match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(busy) => Ok(busy == 1),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::DatabaseBusy =>
        {
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

fn misuse(message: String) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
        Some(message),
    )
}

fn domain_arg(domain: &str) -> anyhow::Result<String> {
    let domain = normalise_host(domain);
    anyhow::ensure!(domain.contains('.'), "{domain:?} names no domain");
    Ok(domain)
}

fn domain_on(rules: &[DomainRow], host: &str) -> bool {
    rules
        .iter()
        .filter(|r| domain_rule_matches(&r.domain, host))
        .max_by_key(|r| r.domain.len())
        .map(|r| r.enabled)
        .or_else(|| default_domain_enabled(host))
        .unwrap_or(true)
}

pub(crate) fn now_secs() -> i64 {
    SystemClock.now().as_second()
}
