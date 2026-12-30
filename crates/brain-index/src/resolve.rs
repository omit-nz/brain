//! The note a person or a model names: by id or vault path, or by a path without `.md` or a title
//! that only one note answers to, a correction
//! standing for what it corrects. Read through `known`, so a caller is never shown a note it may not read.

use std::collections::HashSet;
use std::fmt;

use brain_note::norm;

use crate::{Index, Noted, recent};

/// Earlier releases began a correction's title with this.
pub const CORRECTION_LABEL: &str = "Correction: ";

/// How many near notes a miss lists.
const NEAR: usize = 5;

/// A name that names no note, or more than one.
#[derive(Debug)]
pub struct Unresolved {
    pub target: String,
    /// The notes `target` could mean, when there are two or more.
    pub same: Vec<Noted>,
    /// When no note is `target`: those sharing most words of it.
    pub near: Vec<Noted>,
}

impl Unresolved {
    /// What went wrong, before the notes are listed.
    pub fn said(&self) -> String {
        let target = &self.target;
        if !self.same.is_empty() {
            return format!(
                "{} notes go by {target}, so brain takes none of them; name one by its id or its whole path:",
                self.same.len()
            );
        }
        let near = if self.near.is_empty() {
            ""
        } else {
            " Near notes:"
        };
        format!(
            "no note is {target}: brain tried it as an id, a path, a path without .md and a title, \
             and a note just written is found once it is indexed.{near}"
        )
    }

    pub fn listed(&self) -> impl Iterator<Item = &Noted> {
        self.same.iter().chain(&self.near)
    }
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said())?;
        for n in self.listed() {
            write!(f, "\n  {}  ({}, id {})", n.title, n.path, n.note)?;
        }
        Ok(())
    }
}

impl std::error::Error for Unresolved {}

/// A name as `recent` matches it, its accents composed as well.
fn fold(name: &str) -> String {
    recent::plain_sigma(&norm::fold(name))
}

impl Index {
    /// `resolve_without` among the notes `read` gives something of, with what it gave: one the
    /// index answers with, or lists on a miss, and `read` gives nothing of is left out and the
    /// name asked again.
    pub fn resolve_given<T>(
        &self,
        target: &str,
        today: jiff::civil::Date,
        read: impl Fn(&str) -> Option<T>,
    ) -> anyhow::Result<(Noted, T)> {
        let mut refused = Vec::new();
        loop {
            let miss = match self.resolve_without(target, today, &refused) {
                Ok(noted) => match read(&noted.path) {
                    Some(given) => return Ok((noted, given)),
                    None => {
                        refused.push(noted.path);
                        continue;
                    }
                },
                Err(miss) => miss,
            };
            let before = refused.len();
            if let Some(unresolved) = miss.downcast_ref::<Unresolved>() {
                let held = unresolved.listed().filter(|n| read(&n.path).is_none());
                refused.extend(held.map(|n| n.path.clone()));
            }
            if refused.len() == before {
                return Err(miss);
            }
        }
    }

    /// The path of every note whose path or title is `target` that a write must not pass over
    /// (`every_name`), whether or not the caller is shown it.
    pub fn all_going_by(&self, target: &str) -> anyhow::Result<Vec<String>> {
        let wanted = fold(target);
        let mut names = self.every_name()?;
        // By its title less an old label only where it corrects a note, as `resolve_without`.
        names.retain(|(path, title, post, corrects)| {
            goes_by(&wanted, path, title, *post).is_some_and(|labelled| !labelled || *corrects)
        });
        Ok(names.into_iter().map(|(path, ..)| path).collect())
    }

    /// The indexed note `target` names, as though no note were at any path in `without`: neither
    /// taken nor listed. An `Unresolved` error when it names none or several.
    pub fn resolve_without(
        &self,
        target: &str,
        today: jiff::civil::Date,
        without: &[String],
    ) -> anyhow::Result<Noted> {
        let found = self.lookup(target)?;
        if let Some(noted) = found.filter(|noted| !without.contains(&noted.path)) {
            return Ok(noted);
        }
        let mut st = self
            .conn
            .prepare("SELECT path, title, path LIKE 'rooms/%' FROM known ORDER BY path")?;
        let mut notes = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        notes.retain(|(path, ..)| !without.contains(path));
        let wanted = fold(target);
        // Paths whose title is the name only once an old correction's label is off it.
        let mut labelled: HashSet<&str> = HashSet::new();
        // Every note the name could mean, so no way of naming one outranks another.
        let mut same: Vec<&str> = notes
            .iter()
            .filter_map(|(path, title, post)| {
                if goes_by(&wanted, path, title, *post)? {
                    labelled.insert(path);
                }
                Some(path.as_str())
            })
            .collect();
        if same.len() > 1 || !labelled.is_empty() {
            let mut history = self.named("notes", today)?;
            // Nor does a note in `without` correct another, or join two.
            history.retain(|n| !without.contains(&n.path));
            // A person may title a note that way; the label is brain's only on a correction.
            same.retain(|path| {
                !labelled.contains(path)
                    || history
                        .iter()
                        .any(|n| n.path == *path && n.corrects.is_some())
            });
            same = recent::standing(&history, &same);
        }
        let named = |paths: &[&str]| -> anyhow::Result<Vec<Noted>> {
            let mut out = Vec::new();
            for path in paths {
                out.extend(self.lookup(path)?);
            }
            Ok(out)
        };
        let mut listed = named(&same)?;
        // Gone or held by a filter since the names were read: as though it were never there.
        if listed.len() < same.len() {
            let dropped = same
                .iter()
                .filter(|path| listed.iter().all(|n| n.path != **path));
            let dropped: Vec<String> = dropped.map(|path| path.to_string()).collect();
            return self.resolve_without(target, today, &[without, &dropped].concat());
        }
        if listed.len() == 1 {
            return Ok(listed.remove(0));
        }
        let near = if same.is_empty() {
            named(&near(&notes, &wanted))?
        } else {
            Vec::new()
        };
        Err(Unresolved {
            target: target.to_string(),
            same: listed,
            near,
        }
        .into())
    }
}

/// How `wanted`, which is folded, names a note: by its path, its path without `.md` or its title,
/// or `Some(true)` by its title only once an old correction's label is off it. A blank name means
/// none, and a room post is another session's message, which no title names.
fn goes_by(wanted: &str, path: &str, title: &str, post: bool) -> Option<bool> {
    if wanted.trim().is_empty() {
        return None;
    }
    let held = fold(path);
    let bare = held.strip_suffix(".md").unwrap_or(&held);
    if held == wanted || bare == wanted || (!post && fold(title) == wanted) {
        return Some(false);
    }
    // Labelled once for each correction of a correction.
    let once = title.strip_prefix(CORRECTION_LABEL);
    let old = !post
        && std::iter::successors(once, |t| t.strip_prefix(CORRECTION_LABEL))
            .any(|rest| fold(rest) == wanted);
    old.then_some(true)
}

/// The paths of the notes whose title or path holds most of the words of `wanted`, which is
/// folded. A word of one or two letters says too little to count.
fn near<'a>(notes: &'a [(String, String, bool)], wanted: &str) -> Vec<&'a str> {
    let words: Vec<&str> = wanted
        .strip_suffix(".md")
        .unwrap_or(wanted)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .collect();
    let mut scored: Vec<(usize, &str)> = notes
        .iter()
        .filter(|(.., post)| !post)
        .filter_map(|(path, title, _)| {
            let held = fold(&format!("{} {}", path.trim_end_matches(".md"), title));
            let shared = words.iter().filter(|w| held.contains(*w)).count();
            (shared > 0).then_some((shared, path.as_str()))
        })
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored
        .into_iter()
        .take(NEAR)
        .map(|(_, path)| path)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use brain_note::Vault;
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
    use rusqlite::functions::FunctionFlags;

    use super::Unresolved;
    use crate::{Index, upgrade};

    /// A note a filter comes to hold between the read of the names and the read of the note it
    /// takes: the answer is a miss, which names no such note.
    #[test]
    fn a_note_held_once_its_name_was_read_is_named_to_no_one() {
        let dir = tempfile::tempdir().unwrap();
        let (root, data) = (dir.path().join("vault"), dir.path().join("data"));
        create_dir_private(&root).unwrap();
        create_dir_private(&data).unwrap();
        let text = b"---\ntitle: Ledger\n---\nwords\n";
        write_atomic(&root, "ledger.md".as_ref(), text, Privacy::Normal).unwrap();
        let vault = Vault::open(&root).unwrap();
        upgrade::ready(&data, &vault, SystemClock.now()).unwrap();
        let mut idx = Index::open(&data).unwrap();
        idx.reindex(&vault, SystemClock.now()).unwrap();
        idx.as_model().unwrap();
        // Lets the one note by once, and holds it from then on.
        let looks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&looks);
        idx.conn
            .create_scalar_function("kept_back", 4, FunctionFlags::SQLITE_UTF8, move |_| {
                Ok(counted.fetch_add(1, Ordering::Relaxed) > 0)
            })
            .unwrap();
        let miss = idx
            .resolve_without("Ledger", SystemClock.today(), &[])
            .map(|noted| noted.path)
            .unwrap_err();
        assert!(
            looks.load(Ordering::Relaxed) > 1,
            "the note was looked at twice"
        );
        assert!(miss.downcast_ref::<Unresolved>().is_some(), "{miss}");
        assert!(!miss.to_string().contains("ledger.md"), "{miss}");
    }

    /// One of two notes of a name held between the read of the names and the read of each: the
    /// other is the note that name means, as though the held one were never there.
    #[test]
    fn the_one_note_left_of_a_name_is_taken_once_the_other_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let (root, data) = (dir.path().join("vault"), dir.path().join("data"));
        create_dir_private(&root).unwrap();
        create_dir_private(&data).unwrap();
        let text = b"---\ntitle: Ledger\n---\nwords\n";
        for name in ["first.md", "second.md"] {
            write_atomic(&root, name.as_ref(), text, Privacy::Normal).unwrap();
        }
        let vault = Vault::open(&root).unwrap();
        upgrade::ready(&data, &vault, SystemClock.now()).unwrap();
        let mut idx = Index::open(&data).unwrap();
        idx.reindex(&vault, SystemClock.now()).unwrap();
        idx.as_model().unwrap();
        // Lets `second.md` by for both reads of the names, and holds it from then on.
        let looks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&looks);
        idx.conn
            .create_scalar_function("kept_back", 4, FunctionFlags::SQLITE_UTF8, move |ctx| {
                let second = ctx.get::<String>(0)? == "second.md";
                Ok(second && counted.fetch_add(1, Ordering::Relaxed) >= 2)
            })
            .unwrap();
        let noted = idx.resolve_without("Ledger", SystemClock.today(), &[]);
        assert!(
            looks.load(Ordering::Relaxed) > 2,
            "the note was held after its name was read"
        );
        assert_eq!(noted.map(|n| n.path).unwrap(), "first.md");
    }
}
