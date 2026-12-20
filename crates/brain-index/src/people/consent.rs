//! What a person said yes to. Facts are only added; `may_record` is the one place a decision reads
//! them.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::Name;
use super::lift::LIFT_OPEN;
use crate::files::{LIFT_REQUEST, LIFT_TAKING, REQUESTS};
use crate::store::{FENCE_LOSS, Store, notice_key};

/// A word this release does not know, so nothing is written or asked under it.
#[derive(Debug, PartialEq, Eq)]
pub struct Unknown;

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal),+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub fn word(self) -> &'static str {
                match self {
                    $($name::$variant => $word),+
                }
            }
        }

        impl FromStr for $name {
            type Err = Unknown;

            fn from_str(word: &str) -> Result<$name, Unknown> {
                match word {
                    $($word => Ok($name::$variant),)+
                    _ => Err(Unknown),
                }
            }
        }
    };
}

words!(
    /// What a yes or a no is about: capturing what someone says or writes, or letting their words
    /// reach a hosted model.
    Scope {
        Record = "record",
        Ai = "ai"
    }
);

words!(
    /// Who stated a fact. `Told` is the person using brain, on the other person's word.
    Source {
        Meet = "meet",
        Whatsapp = "whatsapp",
        Call = "call",
        Mail = "mail",
        Crm = "crm",
        Told = "told"
    }
);

/// What brain knows against recording. `Allow` says only that people have no objection: the source
/// still needs its own consent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Declined,
    /// The record could not be read, so there is no answer, and no answer is no.
    Unreadable,
}

/// Every person a folded name is a name of. The user is not among them.
const NAMED: &str = "SELECT DISTINCT p.id FROM person_names n JOIN people p ON p.id = n.person
     WHERE n.folded = ?1 AND p.kind != 'self'";

/// A person's facts, oldest first; at one instant a decline comes after a grant, so it is the
/// later word. What a card shows and what the check reads are the same rows in the same order.
const FACTS: &str = "SELECT scope, source, state = 'declined', at FROM person_facts
     WHERE person = ?1 ORDER BY at, state = 'declined', id";

/// A no from one source with this evidence that no later yes from that source or `told` has
/// answered.
const STANDING: &str = "SELECT 1 FROM person_facts d
     WHERE d.person = ?1 AND d.scope = ?2 AND d.source = ?3 AND d.state = 'declined'
       AND d.evidence_key = ?4
       AND NOT EXISTS (SELECT 1 FROM person_facts g
         WHERE g.person = d.person AND g.scope = d.scope AND g.source IN (?3, 'told')
           AND g.state = 'granted' AND g.at > d.at)
     LIMIT 1";

/// Whether brain may record people going by these names.
pub fn may_record(store: &Store, names: &[Name], scope: Scope) -> Verdict {
    match any_declined(&store.conn, names, scope) {
        Ok(false) => Verdict::Allow,
        Ok(true) => Verdict::Declined,
        Err(_) => Verdict::Unreadable,
    }
}

fn any_declined(conn: &Connection, names: &[Name], scope: Scope) -> rusqlite::Result<bool> {
    // Anyone may have said a no that was lost.
    let mut declined = lost(conn)?;
    // Every name is read even after a no, so an unreadable record is never half an answer.
    for name in names {
        for person in people_named(conn, name)? {
            declined |= stands_declined(conn, &person, scope)?;
        }
    }
    Ok(declined)
}

fn people_named(conn: &Connection, name: &Name) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached(NAMED)?
        .query_map([name.folded()], |r| r.get(0))?
        .collect()
}

/// Whether a no stands on `person` for `scope`: some source's latest word is no, and the person
/// using brain has not said yes after everything else.
fn stands_declined(conn: &Connection, person: &str, scope: Scope) -> rusqlite::Result<bool> {
    let mut latest: HashMap<String, bool> = HashMap::new();
    let mut lifted = false;
    let mut stmt = conn.prepare_cached(FACTS)?;
    let mut rows = stmt.query([person])?;
    while let Some(row) = rows.next()? {
        let (about, source, declined): (String, String, bool) =
            (row.get(0)?, row.get(1)?, row.get(2)?);
        // A newer release's no about something this one cannot name: no yes here lifts it.
        if declined && about.parse::<Scope>().is_err() {
            return Ok(true);
        }
        if about != scope.word() || (!declined && source.parse::<Source>().is_err()) {
            continue;
        }
        lifted = !declined && source == Source::Told.word();
        latest.insert(source, declined);
    }
    Ok(!lifted && latest.into_values().any(|declined| declined))
}

/// Every person going by `name` on whom a no for `scope` stands, with the newest fact held on
/// them: what a lift is asked on.
pub fn standing(
    store: &Store,
    name: &Name,
    scope: Scope,
) -> anyhow::Result<Vec<(String, Option<i64>)>> {
    let mut found = Vec::new();
    for person in people_named(&store.conn, name)? {
        if stands_declined(&store.conn, &person, scope)? {
            let newest = newest(&store.conn, &person)?;
            found.push((person, newest));
        }
    }
    Ok(found)
}

/// One thing a person said, as it is written: the words are kept as they are, so one this release
/// does not know is shown, never dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub scope: String,
    pub source: String,
    pub declined: bool,
    pub at: String,
}

/// A person, and what they said yes or no to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub display_name: String,
    pub facts: Vec<Fact>,
    /// Their words are not for a hosted model: they are left out of what an AI is shown.
    pub ai_declined: bool,
}

/// Every person going by `name`, with their facts, oldest first. The user is not among them.
pub fn card(store: &Store, name: &Name) -> anyhow::Result<Vec<Card>> {
    let conn = &store.conn;
    let mut cards = Vec::new();
    for id in people_named(conn, name)? {
        let display_name = conn.query_row(
            "SELECT display_name FROM people WHERE id = ?1",
            [&id],
            |r| r.get(0),
        )?;
        let facts = conn
            .prepare_cached(FACTS)?
            .query_map([&id], |r| {
                Ok(Fact {
                    scope: r.get(0)?,
                    source: r.get(1)?,
                    declined: r.get(2)?,
                    at: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let ai_declined = stands_declined(conn, &id, Scope::Ai)?;
        cards.push(Card {
            id,
            display_name,
            facts,
            ai_declined,
        });
    }
    Ok(cards)
}

/// The highest row among every no held: it moves whenever a no is written.
pub fn latest_decline(store: &Store) -> anyhow::Result<Option<i64>> {
    Ok(store.conn.query_row(
        "SELECT max(rowid) FROM person_facts WHERE state = 'declined'",
        [],
        |r| r.get(0),
    )?)
}

/// The highest row of the facts held on `person`: arrival order, which `at` is not.
pub(super) fn newest(conn: &Connection, person: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT max(rowid) FROM person_facts WHERE person = ?1",
        [person],
        |r| r.get(0),
    )
}

/// The person's yes to the `fence_loss` notice: people may be recorded again, apart from those
/// known to have said no. `false` when no loss waited for it. Past sessions stay as they are.
pub fn acknowledge_loss(store: &Store) -> anyhow::Result<bool> {
    crate::sessions::fenced(&store.data, &store.conn, |_| {
        let waiting = lost(&store.conn)?;
        store.withdraw(FENCE_LOSS)?;
        Ok(waiting)
    })
}

/// Whether a lost record came back without all of who had said no, and the person has not yet
/// answered that.
fn lost(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1)",
        [notice_key(FENCE_LOSS)],
        |r| r.get(0),
    )
}

/// Writes that someone going by `names` said no, on every person of each name, making one when
/// there is none, all in one transaction. Saying it again while it stands writes nothing, unless a
/// lift window is open or a lift request waits for one: then it is a newer word, and the yes lifts
/// nothing. A window left open by a stopped daemon counts as open until the next start says it
/// unanswered. A request file left behind while the daemon is stopped counts as a waiting lift
/// until the daemon next starts and drops it, so repeats are written meanwhile.
pub fn note_decline(
    store: &Store,
    names: &[Name],
    scope: Scope,
    source: Source,
    evidence: &str,
    now: Timestamp,
) -> anyhow::Result<()> {
    crate::sessions::fenced(&store.data, &store.conn, |tx| {
        write_decline(
            tx,
            &store.data,
            names,
            scope,
            source,
            evidence,
            now,
            "source",
        )
    })
}

/// What the person using brain tells it: the same no, from `told`, on a person they made.
pub fn tell_decline(
    store: &Store,
    names: &[Name],
    scope: Scope,
    now: Timestamp,
) -> anyhow::Result<()> {
    crate::sessions::fenced(&store.data, &store.conn, |tx| {
        write_decline(tx, &store.data, names, scope, Source::Told, "", now, "user")
    })
}

#[allow(clippy::too_many_arguments)]
fn write_decline(
    tx: &Connection,
    data: &Path,
    names: &[Name],
    scope: Scope,
    source: Source,
    evidence: &str,
    now: Timestamp,
    made_by: &str,
) -> anyhow::Result<()> {
    let now = now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let lifting = tx
        .query_row("SELECT value FROM meta WHERE key = ?1", [LIFT_OPEN], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .is_some_and(|open| !open.is_empty())
        || [LIFT_REQUEST, LIFT_TAKING].iter().any(|file| {
            // Only a request plainly absent counts as none; one that cannot be read may wait.
            !matches!(fs::symlink_metadata(data.join(REQUESTS).join(file)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        });
    let mut people = Vec::new();
    for name in names {
        let found = people_named(tx, name)?;
        if found.is_empty() {
            people.push(make(tx, name, &now, made_by)?);
        }
        people.extend(found);
    }
    for person in people {
        let standing = tx
            .query_row(
                STANDING,
                [&person, scope.word(), source.word(), evidence],
                |_| Ok(()),
            )
            .optional()?;
        if standing.is_some() && !lifting {
            continue;
        }
        // Never before what is already held, so a slow clock cannot bury a no.
        let newest: Option<String> = tx.query_row(
            "SELECT max(at) FROM person_facts WHERE person = ?1",
            [&person],
            |r| r.get(0),
        )?;
        let at = newest.map_or_else(|| now.clone(), |held| held.max(now.clone()));
        tx.execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at, evidence_key)
             VALUES (?1, ?2, ?3, ?4, 'declined', ?5, ?6)",
            params![
                Uuid::now_v7().to_string(),
                person,
                scope.word(),
                source.word(),
                at,
                evidence
            ],
        )?;
    }
    Ok(())
}

/// A person a source named, new to brain.
fn make(tx: &Connection, name: &Name, now: &str, made_by: &str) -> rusqlite::Result<String> {
    let id = Uuid::now_v7().to_string();
    tx.execute(
        "INSERT INTO people(id, display_name, kind, made_by, created_at)
         VALUES (?1, ?2, 'person', ?4, ?3)",
        [&id, name.text(), now, made_by],
    )?;
    tx.execute(
        "INSERT INTO person_names(id, person, name, folded, origin)
         VALUES (?1, ?2, ?3, ?4, 'source')",
        [
            &format!("{id}:{}", name.folded()),
            &id,
            name.text(),
            name.folded(),
        ],
    )?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, Durability};
    use brain_platform::fs::{Privacy, remove, remove_any, write_atomic};

    #[test]
    fn may_record_uses_the_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(
            &dir.path().join(crate::files::BRAIN),
            crate::store::MIGRATIONS,
            Durability::Full,
        )
        .unwrap();
        for query in [NAMED, FACTS, STANDING] {
            let plan: Vec<String> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
                .unwrap()
                .query_map(
                    rusqlite::params_from_iter(std::iter::repeat_n(
                        "x",
                        conn.prepare(query).unwrap().parameter_count(),
                    )),
                    |r| r.get(3),
                )
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert!(
                !plan.iter().any(|step| step.starts_with("SCAN")),
                "{plan:?}"
            );
        }
    }

    /// A lift request left, or being read, is a window open: the same no said again is written.
    /// With no request there, the repeat writes nothing again.
    #[test]
    fn a_repeat_while_a_lift_request_waits_is_written() {
        let dir = tempfile::tempdir().unwrap();
        drop(
            db::open(
                &dir.path().join(crate::files::BRAIN),
                crate::store::MIGRATIONS,
                Durability::Full,
            )
            .unwrap(),
        );
        let put = |rel: &Path| write_atomic(dir.path(), rel, b"{}", Privacy::Private).unwrap();
        let request = |file: &str| Path::new(crate::files::REQUESTS).join(file);
        put(Path::new(crate::files::BRAIN_MADE));
        let store = Store::open_current(dir.path(), std::time::Duration::from_secs(5)).unwrap();
        let ana = [Name::new("Ana Example").unwrap()];
        let now: Timestamp = "2026-11-02T12:00:00Z".parse().unwrap();
        let no = || note_decline(&store, &ana, Scope::Record, Source::Meet, "room", now);
        let rows = || -> i64 {
            store
                .conn
                .query_row("SELECT count(*) FROM person_facts", [], |r| r.get(0))
                .unwrap()
        };
        no().unwrap();
        no().unwrap();
        assert_eq!(rows(), 1);
        put(&request(crate::files::LIFT_REQUEST));
        no().unwrap();
        assert_eq!(rows(), 2);
        remove(&dir.path().join(request(crate::files::LIFT_REQUEST))).unwrap();
        put(&request(crate::files::LIFT_TAKING));
        no().unwrap();
        assert_eq!(rows(), 3);
        remove(&dir.path().join(request(crate::files::LIFT_TAKING))).unwrap();
        no().unwrap();
        assert_eq!(rows(), 3);
    }

    /// A request that cannot be looked at may still be waiting: the repeat is written.
    #[test]
    fn a_repeat_while_the_request_cannot_be_read_is_written() {
        // A file where a directory should be reads as NotFound on Windows.
        if std::env::consts::FAMILY == "windows" {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        drop(
            db::open(
                &dir.path().join(crate::files::BRAIN),
                crate::store::MIGRATIONS,
                Durability::Full,
            )
            .unwrap(),
        );
        let put = |rel: &Path| write_atomic(dir.path(), rel, b"{}", Privacy::Private).unwrap();
        put(Path::new(crate::files::BRAIN_MADE));
        let store = Store::open_current(dir.path(), std::time::Duration::from_secs(5)).unwrap();
        let ana = [Name::new("Ana Example").unwrap()];
        let now: Timestamp = "2026-11-02T12:00:00Z".parse().unwrap();
        let no = || note_decline(&store, &ana, Scope::Record, Source::Meet, "room", now);
        no().unwrap();
        let requests = dir.path().join(crate::files::REQUESTS);
        remove_any(&requests).unwrap();
        put(Path::new(crate::files::REQUESTS));
        let err = fs::symlink_metadata(requests.join(crate::files::LIFT_REQUEST)).unwrap_err();
        assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
        no().unwrap();
        let rows: i64 = store
            .conn
            .query_row("SELECT count(*) FROM person_facts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
    }
}
