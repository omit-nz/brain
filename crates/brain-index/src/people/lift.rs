//! Lifting a no: the person using brain says yes, in a window, and only then is anything written.

use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::Scope;
use super::consent::newest;
use crate::store::Store;

/// The store's key that is not empty while a lift window waits for its answer.
pub const LIFT_OPEN: &str = "lift.open";

/// What came of asking to lift.
#[derive(Debug, PartialEq, Eq)]
pub enum Lifted {
    Granted,
    /// A fact arrived after the ones the person was asked about, so nothing is lifted.
    Newer,
    /// A person asked about is no longer held.
    NoPerson,
}

/// The name a person is shown by, for the window asking about them.
pub fn display_name(store: &Store, person: &str) -> anyhow::Result<Option<String>> {
    Ok(store
        .conn
        .query_row(
            "SELECT display_name FROM people WHERE id = ?1 AND kind != 'self'",
            [person],
            |r| r.get(0),
        )
        .optional()?)
}

/// Writes a `told` grant for each of `people`, with `note` as its evidence, when each still has
/// no fact newer than the row it was read at, all in one transaction with the meta keys `kept`,
/// so a stop never leaves the grant without what came of it. A grant is dated strictly after what
/// is held, so it is the later word and a no dated ahead of the clock does not win. Only the
/// daemon calls this, on a yes.
pub fn lift(
    store: &Store,
    people: &[(String, Option<i64>)],
    scope: Scope,
    note: &str,
    now: Timestamp,
    kept: &[(&str, &str)],
) -> anyhow::Result<Lifted> {
    crate::sessions::fenced(&store.data, &store.conn, |tx| {
        let lifted = grant(tx, people, scope, note, now)?;
        if lifted == Lifted::Granted {
            for (key, value) in kept {
                store.set_meta(key, value)?;
            }
        }
        Ok(lifted)
    })
}

fn grant(
    tx: &Connection,
    people: &[(String, Option<i64>)],
    scope: Scope,
    note: &str,
    now: Timestamp,
) -> anyhow::Result<Lifted> {
    for (person, read) in people {
        let held: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM people WHERE id = ?1 AND kind != 'self')",
            [person],
            |r| r.get(0),
        )?;
        if !held {
            return Ok(Lifted::NoPerson);
        }
        if newest(tx, person)? != *read {
            return Ok(Lifted::Newer);
        }
    }
    for (person, _) in people {
        let newest: Option<String> = tx.query_row(
            "SELECT max(at) FROM person_facts WHERE person = ?1",
            [person],
            |r| r.get(0),
        )?;
        let mut at = now;
        if let Some(held) = newest {
            let held: Timestamp = held.parse()?;
            at = at.max(held.checked_add(SignedDuration::from_secs(1))?);
        }
        tx.execute(
            "INSERT INTO person_facts(id, person, scope, source, state, at, evidence_key)
             VALUES (?1, ?2, ?3, 'told', 'granted', ?4, ?5)",
            params![
                Uuid::now_v7().to_string(),
                person,
                scope.word(),
                at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
                note
            ],
        )?;
    }
    Ok(Lifted::Granted)
}
