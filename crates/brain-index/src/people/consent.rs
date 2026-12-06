//! What a person said yes to. Facts are only added; `may_record` is the one place a decision reads
//! them.

use std::collections::HashMap;
use std::str::FromStr;

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use uuid::Uuid;

use super::Name;
use crate::store::Store;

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
            fn word(self) -> &'static str {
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
/// later word.
const FACTS: &str = "SELECT scope, source, state = 'declined' FROM person_facts
     WHERE person = ?1 ORDER BY at, state = 'declined', id";

/// The newest word on a person's scope from one source or from `told`.
const LAST_WORD: &str = "SELECT source, state, evidence_key FROM person_facts
     WHERE person = ?1 AND scope = ?2 AND source IN (?3, 'told')
     ORDER BY at DESC, state = 'declined' DESC, id DESC LIMIT 1";

/// Whether brain may record people going by these names.
pub fn may_record(store: &Store, names: &[Name], scope: Scope) -> Verdict {
    match any_declined(&store.conn, names, scope) {
        Ok(false) => Verdict::Allow,
        Ok(true) => Verdict::Declined,
        Err(_) => Verdict::Unreadable,
    }
}

fn any_declined(conn: &Connection, names: &[Name], scope: Scope) -> rusqlite::Result<bool> {
    let mut declined = false;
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
        if about.parse::<Scope>().is_err() {
            // A newer release's no about something this one cannot name: no yes here lifts it.
            if declined {
                return Ok(true);
            }
            continue;
        }
        if about != scope.word() || (!declined && source.parse::<Source>().is_err()) {
            continue;
        }
        lifted = !declined && source == Source::Told.word();
        latest.insert(source, declined);
    }
    Ok(!lifted && latest.into_values().any(|declined| declined))
}

/// Writes that someone going by `name` said no, on every person of that name, making one when
/// there is none. Saying it again while it stands writes nothing.
pub fn note_decline(
    store: &Store,
    name: &Name,
    scope: Scope,
    source: Source,
    evidence: &str,
    now: Timestamp,
) -> anyhow::Result<()> {
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let now = now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut people = people_named(&tx, name)?;
    if people.is_empty() {
        people.push(make(&tx, name, &now)?);
    }
    for person in people {
        let last: Option<(String, String, String)> = tx
            .query_row(LAST_WORD, [&person, scope.word(), source.word()], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        if last.is_some_and(|(by, state, held)| {
            by == source.word() && state == "declined" && held == evidence
        }) {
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
    tx.commit()?;
    Ok(())
}

/// A person a source named, new to brain.
fn make(tx: &Transaction, name: &Name, now: &str) -> rusqlite::Result<String> {
    let id = Uuid::now_v7().to_string();
    tx.execute(
        "INSERT INTO people(id, display_name, kind, made_by, created_at)
         VALUES (?1, ?2, 'person', 'source', ?3)",
        [&id, name.text(), now],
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

    #[test]
    fn may_record_uses_the_indexes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = db::open(
            &dir.path().join(crate::files::STORE),
            crate::store::MIGRATIONS,
            Durability::Full,
        )
        .unwrap();
        for query in [NAMED, FACTS, LAST_WORD] {
            let plan: Vec<String> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
                .unwrap()
                .query_map(
                    rusqlite::params_from_iter(std::iter::repeat_n(
                        "x",
                        query.matches('?').count(),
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
}
