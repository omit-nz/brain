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
    /// The indexed note `target` names; an `Unresolved` error when it names none or several.
    pub fn resolve(&self, target: &str, today: jiff::civil::Date) -> anyhow::Result<Noted> {
        if let Some(noted) = self.lookup(target)? {
            return Ok(noted);
        }
        let notes = self.known_names()?;
        let wanted = fold(target);
        // Paths whose title is the name only once an old correction's label is off it.
        let mut labelled: HashSet<&str> = HashSet::new();
        // Every note the name could mean, so no way of naming one outranks another. A blank name
        // means none, and a room post is another session's message, which no title names.
        let mut same: Vec<&str> = notes
            .iter()
            .filter(|(path, title, post)| {
                if wanted.trim().is_empty() {
                    return false;
                }
                let held = fold(path);
                let bare = held.strip_suffix(".md").unwrap_or(&held);
                if held == wanted || bare == wanted || (!post && fold(title) == wanted) {
                    return true;
                }
                // Labelled once for each correction of a correction.
                let once = title.strip_prefix(CORRECTION_LABEL);
                let old = !post
                    && std::iter::successors(once, |t| t.strip_prefix(CORRECTION_LABEL))
                        .any(|rest| fold(rest) == wanted);
                if old {
                    labelled.insert(path);
                }
                old
            })
            .map(|(path, ..)| path.as_str())
            .collect();
        if same.len() > 1 || !labelled.is_empty() {
            let history = self.named("notes", today)?;
            // A person may title a note that way; the label is brain's only on a correction.
            same.retain(|path| {
                !labelled.contains(path)
                    || history
                        .iter()
                        .any(|n| n.path == *path && n.corrects.is_some())
            });
            same = recent::standing(&history, &same);
        }
        if let [path] = same[..] {
            return self.held(path);
        }
        let near = if same.is_empty() {
            near(&notes, &wanted)
        } else {
            Vec::new()
        };
        let named = |paths: Vec<&str>| -> anyhow::Result<Vec<Noted>> {
            let mut out = Vec::new();
            for path in paths {
                out.extend(self.lookup(path)?);
            }
            Ok(out)
        };
        Err(Unresolved {
            target: target.to_string(),
            same: named(same)?,
            near: named(near)?,
        }
        .into())
    }

    /// What `resolve` says of `target` when no note answers to it, `without` being a note this
    /// asker may not read after all: the same miss, its near notes leaving that one out.
    pub fn missed(&self, target: &str, without: &str) -> anyhow::Result<Unresolved> {
        let mut notes = self.known_names()?;
        notes.retain(|(path, ..)| path != without);
        let mut out = Vec::new();
        for path in near(&notes, &fold(target)) {
            out.extend(self.lookup(path)?);
        }
        Ok(Unresolved {
            target: target.to_string(),
            same: Vec::new(),
            near: out,
        })
    }

    /// Every note the asker may read, as a name is matched against it: its path, its title, and
    /// whether it is a room post.
    fn known_names(&self) -> anyhow::Result<Vec<(String, String, bool)>> {
        let mut st = self
            .conn
            .prepare("SELECT path, title, path LIKE 'rooms/%' FROM known ORDER BY path")?;
        let notes = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(notes)
    }

    /// The note at `path`, which was just read from the index.
    fn held(&self, path: &str) -> anyhow::Result<Noted> {
        self.lookup(path)?
            .ok_or_else(|| anyhow::anyhow!("{path} left the index while brain read it; try again"))
    }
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
