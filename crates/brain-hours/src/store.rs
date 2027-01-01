//! The hours namespace of `brain.db`: the client directory and the switch.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::bail;
use brain_index::db::{self, Durability};
use brain_index::{files, fold, scrub};
use jiff::tz::TimeZone;
use rusqlite::{Connection, OptionalExtension, Params, params};

use crate::directory::{Client, Directory, DirectoryClient, Project, Sign, SignKind};

/// The hours steps of brain 0.9.0's own file, frozen as that release shipped them.
pub const LEGACY_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[("0001_hours", include_str!("../migrations/0001_hours.sql"))],
};

/// What `brain.db` takes of the hours record of a release before it.
pub const LEGACY: fold::Legacy<'static> = fold::Legacy {
    file: files::HOURS,
    steps: LEGACY_HOURS_MIGRATIONS,
    copies: Some(files::HOURS_COPIES),
    made: Some(files::HOURS_MADE),
    tables: &[
        ("hours_meta", "meta"),
        ("clients", "clients"),
        ("client_domains", "client_domains"),
        ("client_contacts", "client_contacts"),
        ("projects", "projects"),
        ("project_signs", "project_signs"),
        ("settings", "settings"),
        ("hour_spans", "hour_spans"),
        ("weeks", "weeks"),
    ],
};

/// The hours namespace of `files::BRAIN`.
pub const BRAIN_HOURS_MIGRATIONS: &db::Migrations = &db::Migrations {
    namespace: "hours",
    steps: &[(
        "0001_hours_truth",
        include_str!("../migrations/brain_hours/0001_hours_truth.sql"),
    )],
};

/// How long a change waits for another, as a writer's open does.
const BUSY: Duration = Duration::from_secs(5);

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

/// Counts a change to whatever places hours, so hours already placed are read again.
const COUNT: &str = "UPDATE settings SET value = value + 1 WHERE key = 'directory_version'";

impl Hours {
    pub fn open(data: &Path) -> anyhow::Result<Hours> {
        Hours::open_in(data, TimeZone::system())
    }

    /// `open`, with days and weeks counted in `tz`. Never made here: until a writer has made the
    /// store, `store::Updating`.
    pub fn open_in(data: &Path, tz: TimeZone) -> anyhow::Result<Hours> {
        let conn = db::open_made(
            data,
            files::BRAIN,
            BRAIN_HOURS_MIGRATIONS,
            Durability::Full,
            BUSY,
        )?;
        Ok(Hours {
            conn,
            data: data.to_path_buf(),
            tz,
        })
    }

    /// Makes a change that may place hours differently, and counts it in the same change when it
    /// wrote something. A contact places nothing, and a client's domains, projects and signs go
    /// only with the client.
    fn placing(&self, sql: &str, params: impl Params) -> anyhow::Result<()> {
        self.transaction(|| {
            if self.conn.execute(sql, params)? > 0 {
                self.conn.execute(COUNT, [])?;
            }
            Ok(())
        })
    }

    /// Adds a client, or updates one with this id.
    pub fn client_add(&self, client: &Client) -> anyhow::Result<()> {
        self.placing(
            "INSERT INTO clients(id, name, active) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, active = excluded.active
             WHERE name IS NOT excluded.name OR active IS NOT excluded.active",
            params![client.id, client.name, client.active],
        )
    }

    pub fn domain_add(&self, client_id: &str, domain: &str) -> anyhow::Result<()> {
        self.known_client(client_id)?;
        // A blank domain would match a page whose address has no host.
        let domain = domain.trim();
        if domain.is_empty() {
            bail!("a domain cannot be blank");
        }
        self.placing(
            "INSERT OR IGNORE INTO client_domains(client_id, domain) VALUES (?1, ?2)",
            params![client_id, domain.to_lowercase()],
        )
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
        self.placing(
            "INSERT INTO projects(id, client_id, name) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET client_id = excluded.client_id, name = excluded.name
             WHERE client_id IS NOT excluded.client_id OR name IS NOT excluded.name",
            params![id, client_id, name],
        )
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
        self.placing(
            "INSERT OR IGNORE INTO project_signs(project_id, kind, value) VALUES (?1, ?2, ?3)",
            params![project_id, kind.as_str(), value],
        )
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
        // A copy the client is taken out of is counted too, so one brought back is read again.
        let scrubbed = self.in_every_copy("clients", |copy| {
            let removed = copy.execute("DELETE FROM clients WHERE id = ?1", [id])?;
            if removed > 0 {
                copy.execute(COUNT, [])?;
            }
            Ok(removed)
        })?;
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
            self.placing("DELETE FROM clients WHERE id = ?1", [id])
        })
    }

    /// Runs `work` in every copy and archived record holding `table`, once the change has
    /// committed, so one brought back never undoes it. What `work` does to one is kept together.
    /// The rows it says it changed, in all of them.
    fn in_every_copy(
        &self,
        table: &str,
        work: impl Fn(&Connection) -> rusqlite::Result<usize>,
    ) -> anyhow::Result<usize> {
        let outcome = scrub::in_every_target(&self.data, &[table], |conn| {
            let change = conn.unchecked_transaction()?;
            let changed = work(&change)?;
            change.commit()?;
            Ok(changed)
        })?;
        Ok(outcome.changed)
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
        directory_of(&self.conn)
    }

    /// Runs `work` as one change: everything it writes is kept, or on a failure none of it. One
    /// inside another is part of it. The write is taken at the start: one taken after a read
    /// fails at once, with no wait, when another writer got in between.
    pub fn transaction<T>(&self, work: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
        let (begin, keep, undo) = if self.conn.is_autocommit() {
            ("BEGIN IMMEDIATE", "COMMIT", "ROLLBACK")
        } else {
            (
                "SAVEPOINT hours",
                "RELEASE hours",
                "ROLLBACK TO hours; RELEASE hours",
            )
        };
        self.conn.execute_batch(begin)?;
        let done = work().and_then(|out| {
            self.conn.execute_batch(keep)?;
            Ok(out)
        });
        if done.is_err() {
            // The failure that brought us here is the one to say.
            let _ = self.conn.execute_batch(undo);
        }
        done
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
    /// Off reaches every copy too, so a restored record never turns hours back on.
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
            self.in_every_copy("settings", |copy| {
                copy.execute(
                    "INSERT INTO settings(key, value) VALUES (?1, 'off')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [SWITCH],
                )
            })?;
        }
        Ok(())
    }
}

/// The client directory of a reader that may write nothing, as a command run in a sandbox is.
pub fn read_directory(data: &Path) -> anyhow::Result<Directory> {
    let busy = Duration::from_secs(1);
    let conn = db::open_made_read_only(data, files::BRAIN, BRAIN_HOURS_MIGRATIONS, busy)?;
    directory_of(&conn)
}

fn directory_of(conn: &Connection) -> anyhow::Result<Directory> {
    // One read of one state, or a project moved to a client added meanwhile is in neither. A
    // caller already in a transaction has that.
    let _one_state = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let mut clients = Vec::new();
    let mut stmt = conn.prepare("SELECT id, name, active FROM clients ORDER BY id")?;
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
        let mut stmt = conn.prepare(&format!(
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
    let mut stmt = conn.prepare("SELECT id, client_id, name, active FROM projects ORDER BY id")?;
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
    let mut stmt = conn.prepare(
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

    /// A commit refused leaves no change open, and nothing of it kept.
    #[test]
    fn a_change_refused_at_its_commit_is_rolled_back() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(files::BRAIN);
        let h = Hours {
            conn: db::open(&path, BRAIN_HOURS_MIGRATIONS, Durability::Full).unwrap(),
            data: data.path().to_path_buf(),
            tz: TimeZone::UTC,
        };
        // A foreign key checked only at the commit, so the commit is what fails.
        let failed = h.transaction(|| {
            h.conn.execute_batch(
                "PRAGMA defer_foreign_keys = ON;
                 INSERT INTO client_domains VALUES ('nobody', 'a.example')",
            )?;
            Ok(())
        });
        assert!(failed.is_err());
        assert!(h.conn.is_autocommit(), "the change is still open");
        let domains = "SELECT count(*) FROM client_domains";
        let held: i64 = h.conn.query_row(domains, [], |r| r.get(0)).unwrap();
        assert_eq!(held, 0);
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
