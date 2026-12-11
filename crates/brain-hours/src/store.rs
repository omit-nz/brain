//! `hours.db`: the client directory and the switch.

use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use brain_index::copies::{self, Copied, Restored};
use brain_index::db::{self, Durability};
use brain_index::files;
use brain_platform::fs::{Privacy, create_dir_private, create_new, remove, write_atomic};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};

/// The hours steps of brain 0.9.0's own file, frozen as that release shipped them.
pub const LEGACY_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[("0001_hours", include_str!("../migrations/0001_hours.sql"))],
};

/// The hours namespace of `files::BRAIN`.
pub const BRAIN_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours_truth",
        include_str!("../migrations/brain_hours/0001_hours_truth.sql"),
    )],
};

pub const FILE: &str = files::HOURS;

const COPIED: Copied<'static> = Copied {
    file: files::HOURS,
    dir: files::HOURS_COPIES,
    label: "hours",
};

/// The record of hours is lost, and the holder of `writer.lock` is bringing it back.
#[derive(Debug)]
pub struct Restoring;

impl fmt::Display for Restoring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("brain is bringing back its record of your hours; ask again in a moment")
    }
}

impl std::error::Error for Restoring {}

/// Says hours were kept here, so a missing `hours.db` is lost, not yet made. Only the open that
/// made `hours.db` writes it: one written after looking at a file that is there would outlive the
/// removal that follows, which takes the marker before the record, and read the removed record as
/// lost.
fn mark_made(data: &Path) -> anyhow::Result<()> {
    write_atomic(data, Path::new(files::HOURS_MADE), b"", Privacy::Private)?;
    Ok(())
}

/// Whether this folder shows it kept hours, by its marker or its copies.
fn had(data: &Path) -> bool {
    data.join(files::HOURS_MADE).exists() || copies::has_any(&data.join(files::HOURS_COPIES))
}

/// Whether hours were kept here and `hours.db` is gone or empty: by the file's size alone, so it
/// is cheap to ask often.
pub fn lost(data: &Path) -> bool {
    !fs::metadata(data.join(FILE)).is_ok_and(|m| m.is_file() && m.len() > 0) && had(data)
}

/// Makes a daily copy of `hours.db` in `hours-copies/`. With no `hours.db` it does nothing, so a
/// person who never kept hours gains no folder, and a lost one never rotates its copies away.
pub fn copy_today(data: &Path, today: Date) -> anyhow::Result<bool> {
    let path = data.join(FILE);
    if !path.is_file() {
        return Ok(false);
    }
    let open = || {
        db::open_current(
            &path,
            LEGACY_HOURS_MIGRATIONS,
            Durability::Full,
            Duration::from_secs(5),
        )
    };
    // A change waits until the copy is in place, so it is in the copy or the copy is there for
    // its scrub to find: a removal never lands between the copy's read and its rename.
    let mut held = None;
    let made = copies::copy_today(data, &COPIED, today, || {
        let hold = open()?;
        hold.execute_batch("BEGIN IMMEDIATE")
            .context("copying brain's record of your hours")?;
        held = Some(hold);
        open()
    })?;
    drop(held);
    Ok(made)
}

/// The unreadable hours records set aside in `data`, by name.
pub fn set_aside(data: &Path) -> Vec<String> {
    copies::set_aside(data, FILE)
}

/// Brings back a lost or unreadable `hours.db` from its newest copy that reads whole, and says
/// where from when it did. Called only by the holder of `writer.lock`; an `open` finds a lost one
/// `Restoring` and makes none. An empty `hours.db` where hours were never kept is one a first open
/// is making, and is left to it.
pub fn ready(data: &Path, now: Timestamp) -> anyhow::Result<Option<Restored>> {
    let path = data.join(FILE);
    if lost(data) {
        db::clear(&path)?;
    }
    copies::move_unreadable_aside(data, FILE, now)?;
    if path.is_file() || !had(data) {
        return Ok(None);
    }
    let restored = copies::restore(data, &COPIED, &[LEGACY_HOURS_MIGRATIONS], |_, _| Ok(()))?;
    if restored == Restored::Fresh {
        drop(db::open(&path, LEGACY_HOURS_MIGRATIONS, Durability::Full)?);
    }
    Ok(Some(restored))
}

pub struct Hours {
    pub(crate) conn: Connection,
    data: PathBuf,
    /// Where days and weeks start: 04:00 and Monday 04:00 here.
    pub(crate) tz: TimeZone,
}

/// Whether hours are kept: never asked, or the person's last answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Unasked,
    On,
    Off,
}

const SWITCH: &str = "hours";

impl Hours {
    pub fn open(data: &Path) -> anyhow::Result<Hours> {
        Hours::open_in(data, TimeZone::system())
    }

    /// `open`, with days and weeks counted in `tz`.
    /// A lost `hours.db` is `Restoring`: only `ready`, under `writer.lock`, brings it back.
    pub fn open_in(data: &Path, tz: TimeZone) -> anyhow::Result<Hours> {
        let path = data.join(FILE);
        if lost(data) {
            return Err(Restoring.into());
        }
        create_dir_private(data)?;
        // Made exclusively, so only the open that makes the record marks it.
        let made = match create_new(data, Path::new(FILE), b"", Privacy::Private) {
            Ok(()) => true,
            // Holding nothing, it is still being made or its maker was cut short.
            Err(e) if e.kind() == ErrorKind::AlreadyExists => db::holds_nothing(&path)?,
            Err(e) => return Err(e.into()),
        };
        // Marked once hours.db is no longer empty, so the marker never reads it as lost, and
        // before any table, so a record holding tables always has its marker.
        if made {
            db::start(&path)?;
            mark_made(data)?;
        }
        let conn = db::open(&path, LEGACY_HOURS_MIGRATIONS, Durability::Full)?;
        Ok(Hours {
            conn,
            data: data.to_path_buf(),
            tz,
        })
    }

    /// `open`, for a record that must already be there: `None`, and nothing made, when it is not,
    /// so a person who removed their hours never has them made again by a look in the background.
    pub fn open_existing(data: &Path) -> anyhow::Result<Option<Hours>> {
        if lost(data) {
            return Err(Restoring.into());
        }
        let path = data.join(FILE);
        // One holding nothing is left to the door that marks it made.
        if db::holds_nothing(&path)? {
            return Ok(None);
        }
        let conn = db::open_existing(&path, LEGACY_HOURS_MIGRATIONS, Durability::Full)?;
        Ok(conn.map(|conn| Hours {
            conn,
            data: data.to_path_buf(),
            tz: TimeZone::system(),
        }))
    }

    /// Adds a client, or updates one with this id.
    pub fn client_add(&self, client: &Client) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT INTO clients(id, name, active) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, active = excluded.active",
            params![client.id, client.name, client.active],
        )?;
        Ok(())
    }

    pub fn domain_add(&self, client_id: &str, domain: &str) -> anyhow::Result<()> {
        self.known_client(client_id)?;
        // A blank domain would match a page whose address has no host.
        let domain = domain.trim();
        if domain.is_empty() {
            bail!("a domain cannot be blank");
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO client_domains(client_id, domain) VALUES (?1, ?2)",
            params![client_id, domain.to_lowercase()],
        )?;
        Ok(())
    }

    pub fn contact_add(&self, client_id: &str, contact: &str) -> anyhow::Result<()> {
        self.known_client(client_id)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO client_contacts(client_id, contact) VALUES (?1, ?2)",
            params![client_id, contact.trim()],
        )?;
        Ok(())
    }

    pub fn project_add(&self, id: &str, client_id: &str, name: &str) -> anyhow::Result<()> {
        self.known_client(client_id)?;
        self.conn.execute(
            "INSERT INTO projects(id, client_id, name) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET client_id = excluded.client_id, name = excluded.name",
            params![id, client_id, name],
        )?;
        Ok(())
    }

    pub fn sign_add(&self, project_id: &str, kind: SignKind, value: &str) -> anyhow::Result<()> {
        let known: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
            [project_id],
            |r| r.get(0),
        )?;
        if !known {
            bail!("no project {project_id}");
        }
        // A blank sign would match whatever a segment leaves blank.
        let value = value.trim();
        if value.is_empty() {
            bail!("a sign cannot be blank");
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO project_signs(project_id, kind, value) VALUES (?1, ?2, ?3)",
            params![project_id, kind.as_str(), value],
        )?;
        Ok(())
    }

    /// Takes a client off the list, and off what the rules placed on it in weeks still open: a
    /// domain or a sign added in error goes only with its client, so that time is read afresh
    /// even when the client is back on the list by the next reading.
    /// One taken off the list already is taken out of any copy that still holds it, so a removal a
    /// copy failed is finished by running it again.
    pub fn client_remove(&self, id: &str) -> anyhow::Result<()> {
        let known = self.is_client(id)?;
        if known {
            self.remove_listed(id)?;
        }
        let scrubbed = self.in_every_copy("DELETE FROM clients WHERE id = ?1", id)?;
        if !known && scrubbed == 0 {
            bail!("no client {id}");
        }
        Ok(())
    }

    fn remove_listed(&self, id: &str) -> anyhow::Result<()> {
        self.transaction(|| {
            let placed: Vec<(String, i64, i64)> = self
                .conn
                .prepare(
                    "SELECT key, start_ms, end_ms FROM hour_spans
                     WHERE client_id = ?1 AND source = 'rules'",
                )?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            for (key, start, end) in placed {
                if !self.locked(start, end)? {
                    self.conn.execute(
                        "UPDATE hour_spans SET client_id = NULL, project_id = NULL, rule = NULL
                         WHERE key = ?1",
                        [key],
                    )?;
                }
            }
            self.conn
                .execute("DELETE FROM clients WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// Runs `sql` with `arg` in every daily copy once the record has committed, so a copy brought
    /// back never undoes it: through a plain connection, so a copy is never migrated or switched
    /// to WAL. A copy SQLite cannot read is deleted instead; one that fails otherwise fails the
    /// call once every other copy has been changed. The rows changed, in every copy.
    fn in_every_copy(&self, sql: &str, arg: &str) -> anyhow::Result<usize> {
        let dir = self.data.join(files::HOURS_COPIES);
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(0);
        };
        let (mut changed, mut failed) = (0, None);
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "db") {
                continue;
            }
            let scrubbed = db::open_copy(&path).and_then(|conn| {
                let n = conn.execute(sql, [arg])?;
                conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
                Ok(n)
            });
            match scrubbed {
                Ok(n) => changed += n,
                // Rotated away since the folder was read.
                Err(_) if !path.exists() => {}
                Err(e)
                    if matches!(
                        e.sqlite_error_code(),
                        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
                    ) =>
                {
                    remove(&path).with_context(|| format!("removing {}", path.display()))?;
                }
                Err(e) => {
                    failed.get_or_insert(
                        anyhow::Error::from(e).context(format!("changing {}", path.display())),
                    );
                }
            }
        }
        failed.map_or(Ok(changed), Err)
    }

    /// Refuses an id no client has.
    pub(crate) fn known_client(&self, id: &str) -> anyhow::Result<()> {
        if !self.is_client(id)? {
            bail!("no client {id}");
        }
        Ok(())
    }

    fn is_client(&self, id: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM clients WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    pub fn directory(&self) -> anyhow::Result<Directory> {
        let mut clients = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, active FROM clients ORDER BY id")?;
        for row in stmt.query_map([], |r| {
            Ok(DirectoryClient {
                id: r.get(0)?,
                name: r.get(1)?,
                active: r.get(2)?,
                domains: Vec::new(),
                contacts: Vec::new(),
            })
        })? {
            clients.push(row?);
        }
        for (table, column) in [("client_domains", "domain"), ("client_contacts", "contact")] {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT client_id, {column} FROM {table} ORDER BY client_id, {column}"
            ))?;
            for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
                let (id, value) = row?;
                if let Some(c) = clients.iter_mut().find(|c| c.id == id) {
                    match table {
                        "client_domains" => c.domains.push(value),
                        _ => c.contacts.push(value),
                    }
                }
            }
        }
        let mut projects = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, client_id, name, active FROM projects ORDER BY id")?;
        for row in stmt.query_map([], |r| {
            Ok(Project {
                id: r.get(0)?,
                client_id: r.get(1)?,
                name: r.get(2)?,
                active: r.get(3)?,
                signs: Vec::new(),
            })
        })? {
            projects.push(row?);
        }
        let mut stmt = self.conn.prepare(
            "SELECT project_id, kind, value FROM project_signs ORDER BY project_id, kind, value",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, kind, value) = row?;
            let (Some(p), Some(kind)) = (
                projects.iter_mut().find(|p| p.id == id),
                SignKind::parse(&kind),
            ) else {
                continue;
            };
            p.signs.push(Sign { kind, value });
        }
        Ok(Directory { clients, projects })
    }

    /// Runs `work` as one change: everything it writes is kept, or on a failure none of it.
    pub fn transaction<T>(&self, work: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let out = work()?;
        tx.commit()?;
        Ok(out)
    }

    /// One kept value, by its key.
    pub fn setting(&self, key: &str) -> anyhow::Result<Option<String>> {
        let value = "SELECT value FROM settings WHERE key = ?1";
        Ok(self.conn.query_row(value, [key], |r| r.get(0)).optional()?)
    }

    /// Keeps `value` under `key`, or forgets the key.
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> anyhow::Result<()> {
        match value {
            None => self
                .conn
                .execute("DELETE FROM settings WHERE key = ?1", [key])?,
            Some(value) => self.conn.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?,
        };
        Ok(())
    }

    pub fn switch(&self) -> anyhow::Result<Switch> {
        Ok(match self.setting(SWITCH)?.as_deref() {
            Some("on") => Switch::On,
            Some(_) => Switch::Off,
            None => Switch::Unasked,
        })
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        Ok(self.switch()? == Switch::On)
    }

    /// Keeps the person's answer. `Unasked` forgets it, so the window may ask again.
    /// Off reaches every daily copy too, so a restored record never turns hours back on.
    pub fn set_switch(&self, switch: Switch) -> anyhow::Result<()> {
        self.set_setting(
            SWITCH,
            match switch {
                Switch::Unasked => None,
                Switch::On => Some("on"),
                Switch::Off => Some("off"),
            },
        )?;
        if switch == Switch::Off {
            self.in_every_copy(
                "INSERT INTO settings(key, value) VALUES (?1, 'off')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                SWITCH,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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
    fn fresh_brain_db_applies_hours_beside_the_other_namespaces_without_meta_collision() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(files::BRAIN);
        for migrations in [
            brain_index::store::MIGRATIONS,
            brain_index::sessions::BRAIN_SESSIONS_MIGRATIONS,
            brain_index::activity::BRAIN_ACTIVITY_MIGRATIONS,
        ] {
            drop(db::open(&path, migrations, Durability::Full).unwrap());
        }
        let before =
            names(&db::open(&path, brain_index::store::MIGRATIONS, Durability::Full).unwrap());
        let conn = db::open(&path, BRAIN_HOURS_MIGRATIONS, Durability::Full).unwrap();

        let added: Vec<String> = names(&conn)
            .into_iter()
            .filter(|n| !before.contains(n))
            .collect();
        assert_eq!(
            added,
            [
                "client_contacts",
                "client_domains",
                "clients",
                "hour_spans",
                "hour_spans_start",
                "hours_meta",
                "project_signs",
                "projects",
                "settings",
                "weeks",
            ]
        );
        let steps: String = conn
            .query_row(
                "SELECT group_concat(id) FROM schema_migrations WHERE namespace = 'hours'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(steps, "0001_hours_truth");

        // The count starts at nothing, and no trigger moves it: a client added here is not counted.
        conn.execute("INSERT INTO clients(id, name) VALUES ('c', 'C')", [])
            .unwrap();
        let version: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'directory_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, "0");
    }
}
