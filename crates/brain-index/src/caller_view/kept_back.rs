//! What is told of what the filters keep back: the person's listing (`Index::kept_back`), and why
//! a door reads no file straight from disk for a model (`record_refusal`).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use brain_note::norm::normalise;
use brain_note::{Entry, FILTERS, Filter, Skip, Vault, filter_named, rel_key};
use rusqlite::OptionalExtension;

use super::{Held, Hidden, judge_file, list_of, row_held};
use crate::Index;
use crate::db::PlainTarget;

/// Why brain could not judge what it keeps back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unjudged {
    NoVerdict,
    BadList,
    UnknownFilter,
    TooLarge,
    NotUtf8,
    Unreadable,
    Link,
}

/// What the filters keep from a model.
pub struct KeptBack {
    /// Each filter in `FILTERS`' order, with the paths it keeps back.
    pub by_filter: Vec<(&'static Filter, Vec<String>)>,
    /// What is kept back because brain could not judge it.
    pub unjudged: Vec<(String, Unjudged)>,
}

/// What a model is told while the record keeps a filter this brain does not know.
const NEWER_RECORD: &str = "a newer brain made the record of your notes, so this one reads no file \
                            straight from disk for an AI model: update brain";
/// The same, where the record, or a list of filters in it, cannot be read.
const UNREAD_RECORD: &str = "brain cannot read the record of your notes, which a newer brain may \
                             have made, so it reads no file straight from disk for an AI model: \
                             update brain";

/// Why a door reads no file straight from disk for a model, asked of the record in the data folder
/// `data` as a whole, whatever the file: a newer brain has changed its shape, or it keeps a filter
/// this brain does not know, or a list it cannot read, in some row of some vault, a gone note's
/// included, or it is there and cannot be read. None where none of these, and where there is no
/// record.
pub fn record_refusal(data: &Path) -> Option<&'static str> {
    refusal_in(&data.join(crate::files::BRAIN)).unwrap_or(Some(UNREAD_RECORD))
}

fn refusal_in(record: &Path) -> anyhow::Result<Option<&'static str>> {
    match std::fs::symlink_metadata(record) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        // A link is not followed.
        Ok(found) if !found.is_file() => return Ok(Some(UNREAD_RECORD)),
        _ => {}
    }
    // It may be a newer brain's, so it is not checkpointed on close.
    let PlainTarget::Open(conn) = crate::db::open_held_to_read(record)? else {
        return Ok(Some(UNREAD_RECORD));
    };
    // A newer brain's may keep its filters elsewhere, whatever the lists here say.
    match crate::db::check_known(&conn, crate::store::MIGRATIONS) {
        Ok(()) => {}
        Err(e) if e.is::<crate::db::Newer>() => return Ok(Some(NEWER_RECORD)),
        Err(e) => return Err(e),
    }
    // A record from before the column keeps no list.
    let columns = conn.prepare("SELECT * FROM notes")?;
    if columns.column_index("filters").is_err() {
        return Ok(None);
    }
    let mut st = conn.prepare("SELECT DISTINCT filters FROM notes WHERE filters != '[]'")?;
    let mut rows = st.query([])?;
    while let Some(row) = rows.next()? {
        let names: Vec<String> = serde_json::from_str(&row.get::<_, String>(0)?)?;
        if names.iter().any(|n| filter_named(n).is_none()) {
            return Ok(Some(NEWER_RECORD));
        }
    }
    Ok(None)
}

/// A row of the index, as `kept_back` reads it.
struct Row {
    path: String,
    filters: Option<String>,
    made: (Option<i64>, Option<i64>),
}

impl KeptBack {
    fn add(&mut self, mut path: String, held: Option<Held>) {
        // A walk error can name nothing, and is then about somewhere under the notes folder.
        if path.is_empty() {
            path.push('.');
        }
        match held {
            None => {}
            Some(Held::Unjudged(why)) => self.unjudged.push((path, why)),
            Some(Held::By(by)) => {
                for (filter, paths) in &mut self.by_filter {
                    if by.iter().any(|f| f.name == filter.name) {
                        paths.push(path.clone());
                    }
                }
            }
        }
    }
}

impl Index {
    /// What the filters keep from a model, judged as the doors that answer one judge. Nothing is
    /// written, and what this index answers stays as it was. Refused until a pass has read the
    /// vault where it is, since a listing of nothing would read as nothing kept back.
    pub fn kept_back(&self, vault: &Vault) -> anyhow::Result<KeptBack> {
        let read: Option<String> = self
            .conn
            .query_row(
                "SELECT v.path FROM main.meta m JOIN store.vaults v ON v.id = m.value
                 WHERE m.key = 'vault'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let read = read.context("brain has not read your notes yet: run `brain index`")?;
        anyhow::ensure!(
            read == vault.root.to_string_lossy(),
            "your notes folder is at {} now and brain has not read it there: run `brain index`, \
             then ask again",
            vault.root.display()
        );
        std::fs::read_dir(&vault.root).with_context(|| {
            format!(
                "brain cannot list your notes folder {}",
                vault.root.display()
            )
        })?;
        let judge = Hidden {
            model: Some(self.model()?),
            asked: Some(vault.root.clone()),
            ..Hidden::default()
        };
        let mut kept = KeptBack {
            by_filter: FILTERS.iter().map(|f| (f, Vec::new())).collect(),
            unjudged: Vec::new(),
        };
        let mut st = self
            .conn
            .prepare("SELECT path, filters, size, mtime_ns FROM main.notes")?;
        // By `brain_note::norm`, so that a rename that only changes case still finds its row.
        let mut rows: HashMap<Option<String>, Vec<Row>> = HashMap::new();
        for row in st.query_map([], |r| {
            Ok(Row {
                path: r.get(0)?,
                filters: list_of(r.get_ref(1)?).map(str::to_owned),
                made: (r.get(2)?, r.get(3)?),
            })
        })? {
            let row = row?;
            let at = normalise(Path::new(&row.path));
            rows.entry(at).or_default().push(row);
        }
        for entry in vault.walk() {
            // What the walk skips is judged like any note, but for what it never opens: a link,
            // and a folder it cannot list, under which nothing is named. A link is one of these only
            // where it is named as a note or leads to a folder.
            let (rel, closed) = match entry {
                Entry::Note { rel, .. } => (rel, None),
                Entry::Skipped {
                    rel,
                    why: Skip::Link,
                } => {
                    let note = rel.extension().is_some_and(|e| e == "md");
                    if !note {
                        // Passed over only where it is known to lead to no folder.
                        match std::fs::metadata(vault.root.join(&rel)) {
                            Ok(meta) if !meta.is_dir() => continue,
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    ErrorKind::NotFound | ErrorKind::NotADirectory
                                ) =>
                            {
                                continue;
                            }
                            _ => {}
                        }
                    }
                    (rel, Some(Unjudged::Link))
                }
                Entry::Skipped { rel, .. } => {
                    let folder = vault.root.join(&rel).is_dir();
                    (rel, folder.then_some(Unjudged::Unreadable))
                }
            };
            let path = rel_key(&rel);
            // Its own row, or where it has none, one spelled otherwise that holds it.
            let there = rows.get(&normalise(&rel)).map_or(&[][..], Vec::as_slice);
            let row = (there.iter().find(|r| r.path == path)).or_else(|| {
                there.iter().find(|r| {
                    row_held(r.filters.as_deref()).is_some() && !vault.gives(Path::new(&r.path))
                })
            });
            let held = match (closed, row) {
                (Some(why), _) => Some(Held::Unjudged(why)),
                (None, Some(row)) => judge.kept(&path, row.filters.as_deref(), row.made),
                // No row speaks for this path, so the file is all there is.
                (None, None) => judge_file(&vault.root.join(&rel)),
            };
            kept.add(path, held);
        }
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_walk_cannot_name_is_listed_as_the_notes_folder() {
        let mut kept = KeptBack {
            by_filter: Vec::new(),
            unjudged: Vec::new(),
        };
        kept.add(String::new(), Some(Held::Unjudged(Unjudged::Unreadable)));
        assert_eq!(kept.unjudged, [(".".to_owned(), Unjudged::Unreadable)]);
    }
}
