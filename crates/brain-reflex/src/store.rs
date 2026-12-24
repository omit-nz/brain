//! `verdicts.db`: one row per verdict, with what it picked.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use brain_index::scrub::{self, ScrubOutcome};
use brain_index::{db, files, fold};
use jiff::{SignedDuration, Timestamp};
use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};

/// The verdict steps of brain 0.9.0's own file, frozen as that release shipped them.
pub const LEGACY_VERDICTS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "verdicts",
    steps: &[(
        "0001_verdicts",
        include_str!("../migrations/0001_verdicts.sql"),
    )],
};

/// What `cache.db` takes of the verdicts file of a release before it.
pub const LEGACY: fold::Legacy<'static> = fold::Legacy {
    file: files::VERDICTS,
    steps: LEGACY_VERDICTS_MIGRATIONS,
    copies: None,
    made: None,
    tables: &[
        ("reflex_meta", "meta"),
        ("reflex_verdicts", "verdicts"),
        ("reflex_verdict_sources", "verdict_sources"),
        ("reflex_picks", "picks"),
    ],
};

/// The verdicts namespace of `files::CACHE`.
pub const CACHE_VERDICTS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "verdicts",
    steps: &[(
        "0001_verdicts_cache",
        include_str!("../migrations/cache_verdicts/0001_verdicts_cache.sql"),
    )],
};

/// Copies every verdict of the `cache.db` being replaced, `from`, into its rebuild, `to`, so a
/// rebuild loses none and a purged number is never given out again.
pub fn carry(from: &Connection, to: &Connection) -> anyhow::Result<()> {
    // Every table as it was at one moment, so no pick is read without its verdict.
    let from = from.unchecked_transaction()?;
    if !db::has_table(&from, "reflex_verdicts")? {
        return Ok(());
    }
    let tx = to.unchecked_transaction()?;
    // The verdicts before what points at them.
    for table in [
        "reflex_meta",
        "reflex_verdicts",
        "reflex_verdict_sources",
        "reflex_picks",
        "sqlite_sequence",
    ] {
        let mut read = from.prepare(&format!("SELECT * FROM {table}"))?;
        let columns = read.column_count();
        let places = vec!["?"; columns].join(", ");
        // `sqlite_sequence` has no key to replace on, and the inserts above filled it.
        if table == "sqlite_sequence" {
            tx.execute(
                "DELETE FROM sqlite_sequence WHERE name = 'reflex_verdicts'",
                [],
            )?;
        }
        let mut write = tx.prepare(&format!("INSERT INTO {table} VALUES ({places})"))?;
        let mut rows = read.query([])?;
        while let Some(row) = rows.next()? {
            let values: Vec<Value> = (0..columns).map(|i| row.get(i)).collect::<Result<_, _>>()?;
            if table == "sqlite_sequence" && values[0] != Value::Text("reflex_verdicts".into()) {
                continue;
            }
            write.execute(params_from_iter(values))?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// A hook has 250 ms in all, so it never waits long for another writer.
const BUSY: Duration = Duration::from_millis(50);
/// What the daemon waits, whose removals are not tried again.
const PATIENT: Duration = Duration::from_secs(5);

/// How long a verdict nobody labelled is kept.
const RETENTION: SignedDuration = SignedDuration::from_hours(90 * 24);

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub reflex: String,
    pub version: u32,
    pub backend: String,
    pub point: String,
    pub at: Timestamp,
    pub session: Option<String>,
    /// The trace run that holds how it was decided.
    pub run: Option<String>,
    pub input_text: String,
    pub fired: bool,
    pub confidence: f32,
    pub reason: String,
    pub acted: bool,
    pub latency_ms: i64,
    pub picks: Vec<PickRow>,
    /// Whose text this row holds (`note:<id>`, `session:<id>`, `file:<path>`), sorted.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickRow {
    pub key: String,
    pub score: f32,
    pub text: String,
    /// False when it was under the floor or the session had been shown this key.
    pub passed: bool,
}

pub struct Verdicts {
    conn: Connection,
}

impl Verdicts {
    /// The verdicts in the data folder `data`, never made here: until a writer has made the
    /// store, `brain_index::store::Updating`.
    pub fn open(data: &Path) -> anyhow::Result<Verdicts> {
        let conn = db::open_made(
            data,
            files::CACHE,
            CACHE_VERDICTS_MIGRATIONS,
            db::Durability::Normal,
            BUSY,
        )?;
        Ok(Verdicts { conn })
    }

    /// For a caller with no hook's budget to keep.
    pub(crate) fn wait_longer(&self) -> anyhow::Result<()> {
        Ok(self.conn.busy_timeout(PATIENT)?)
    }

    pub fn insert(&mut self, row: &Row) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO reflex_verdicts(reflex, version, point, at, session, run, input_text, fired,
                                  confidence, reason, acted, latency_ms, backend)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                row.reflex,
                row.version,
                row.point,
                row.at.as_second(),
                row.session,
                row.run,
                row.input_text,
                row.fired,
                row.confidence,
                row.reason,
                row.acted,
                row.latency_ms,
                row.backend
            ],
        )?;
        let id = tx.last_insert_rowid();
        for (rank, p) in row.picks.iter().enumerate() {
            tx.execute(
                "INSERT INTO reflex_picks(verdict_id, rank, key, score, text, passed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, rank as i64, p.key, p.score, p.text, p.passed],
            )?;
        }
        for source in &row.sources {
            tx.execute(
                "INSERT OR IGNORE INTO reflex_verdict_sources(verdict_id, source) VALUES (?1, ?2)",
                params![id, source],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every verdict, oldest first.
    pub fn rows(&self) -> anyhow::Result<Vec<Row>> {
        let mut st = self.conn.prepare(
            "SELECT id, reflex, version, point, at, session, run, input_text, fired, confidence,
                    reason, acted, latency_ms, backend
             FROM reflex_verdicts ORDER BY id",
        )?;
        let mut picks = self.conn.prepare(
            "SELECT key, score, text, passed FROM reflex_picks WHERE verdict_id = ?1 ORDER BY rank",
        )?;
        let mut sources = self.conn.prepare(
            "SELECT source FROM reflex_verdict_sources WHERE verdict_id = ?1 ORDER BY source",
        )?;
        let mut rows = st.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            out.push(Row {
                reflex: r.get(1)?,
                version: r.get(2)?,
                point: r.get(3)?,
                at: Timestamp::from_second(r.get(4)?)?,
                session: r.get(5)?,
                run: r.get(6)?,
                input_text: r.get(7)?,
                fired: r.get(8)?,
                confidence: r.get(9)?,
                reason: r.get(10)?,
                acted: r.get(11)?,
                latency_ms: r.get(12)?,
                backend: r.get(13)?,
                sources: sources
                    .query_map([id], |s| s.get(0))?
                    .collect::<Result<_, _>>()?,
                picks: picks
                    .query_map([id], |p| {
                        Ok(PickRow {
                            key: p.get(0)?,
                            score: p.get(1)?,
                            text: p.get(2)?,
                            passed: p.get(3)?,
                        })
                    })?
                    .collect::<Result<_, _>>()?,
            });
        }
        Ok(out)
    }

    /// The keys `backend` of `reflex` has passed in `session`.
    pub fn passed_keys(
        &self,
        reflex: &str,
        backend: &str,
        session: &str,
    ) -> anyhow::Result<HashSet<String>> {
        let mut st = self.conn.prepare(
            "SELECT reflex_picks.key FROM reflex_picks JOIN reflex_verdicts ON reflex_verdicts.id = reflex_picks.verdict_id
             WHERE reflex_verdicts.reflex = ?1 AND reflex_verdicts.backend = ?2 AND reflex_verdicts.session = ?3
                 AND reflex_picks.passed",
        )?;
        let keys = st.query_map([reflex, backend, session], |r| r.get(0))?;
        Ok(keys.collect::<Result<_, _>>()?)
    }

    /// Removes every verdict that holds `source`'s text, labelled or not.
    pub fn purge(&self, source: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM reflex_verdicts WHERE id IN
                 (SELECT verdict_id FROM reflex_verdict_sources WHERE source = ?1)",
            [source],
        )?)
    }

    /// Removes the verdicts nobody labelled that are more than 90 days older than `now`.
    pub fn prune(&self, now: Timestamp) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM reflex_verdicts WHERE at < ?1 AND label IS NULL AND id NOT IN
                 (SELECT verdict_id FROM reflex_picks WHERE label IS NOT NULL)",
            [(now - RETENTION).as_second()],
        )?)
    }
}

/// Takes what holds one of `sources`' text out of every `verdicts.db` the upgrade kept a copy
/// of, which Stage B and the way back read.
pub(crate) fn purge_kept(data: &Path, sources: &[String]) -> anyhow::Result<ScrubOutcome> {
    scrub::in_every_target(data, |conn| {
        if !db::has_table(conn, "verdict_sources")? {
            return Ok(0);
        }
        let mut gone = 0;
        for source in sources {
            gone += conn.execute(
                "DELETE FROM verdicts WHERE id IN
                     (SELECT verdict_id FROM verdict_sources WHERE source = ?1)",
                [source],
            )?;
        }
        Ok(gone)
    })
}

#[cfg(test)]
mod tests {
    use brain_index::db::Durability;

    use super::*;

    /// Every table, index and trigger of `conn`, by name.
    fn names(conn: &Connection) -> Vec<String> {
        let mut st = conn
            .prepare("SELECT name FROM sqlite_master WHERE name NOT GLOB 'sqlite_*' ORDER BY name")
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn a_reader_before_brain_made_creates_nothing() {
        let data = tempfile::tempdir().unwrap();
        let Err(e) = Verdicts::open(data.path()) else {
            panic!("opened a folder no writer made");
        };
        assert!(e.is::<brain_index::store::Updating>(), "{e:#}");
        assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
    }

    #[test]
    fn fresh_cache_db_applies_verdicts_beside_the_other_namespaces_without_meta_collision() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(files::CACHE);
        for migrations in [
            db::INDEX_MIGRATIONS,
            brain_index::sessions::CACHE_SESSIONS_MIGRATIONS,
        ] {
            drop(db::open(&path, migrations, Durability::Normal).unwrap());
        }
        let before = names(&db::open(&path, db::INDEX_MIGRATIONS, Durability::Normal).unwrap());
        let conn = db::open(&path, CACHE_VERDICTS_MIGRATIONS, Durability::Normal).unwrap();

        let added: Vec<String> = names(&conn)
            .into_iter()
            .filter(|n| !before.contains(n))
            .collect();
        assert_eq!(
            added,
            [
                "reflex_meta",
                "reflex_picks",
                "reflex_verdict_sources",
                "reflex_verdict_sources_source",
                "reflex_verdicts",
                "reflex_verdicts_session",
            ]
        );
        let steps: String = conn
            .query_row(
                "SELECT group_concat(id) FROM schema_migrations WHERE namespace = 'verdicts'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(steps, "0001_verdicts_cache");

        // A verdict that goes takes its sources and picks with it.
        conn.execute_batch(
            "INSERT INTO reflex_verdicts(id, reflex, version, backend, point, at, input_text,
                 fired, confidence, reason, acted, latency_ms)
             VALUES (1, 'r', 1, 'rule', 'p', 0, 'words', 1, 1.0, '', 0, 0);
             INSERT INTO reflex_verdict_sources(verdict_id, source) VALUES (1, 's');
             INSERT INTO reflex_picks(verdict_id, rank, key, score, text, passed)
             VALUES (1, 0, 'k', 1.0, 'words', 1);
             DELETE FROM reflex_verdicts;",
        )
        .unwrap();
        let left: i64 = conn
            .query_row(
                "SELECT (SELECT count(*) FROM reflex_verdict_sources)
                      + (SELECT count(*) FROM reflex_picks)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }
}
