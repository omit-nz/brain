//! The note a person or a model names: by id, vault path, path without `.md`, or a title only one
//! note has. Read through `known`, so a caller is never shown a note it may not read.

use std::fmt;

use brain_note::norm::fold;

use crate::{Index, Noted};

/// How many near notes a miss lists.
const NEAR: usize = 5;

/// A name that names no note, or more than one.
#[derive(Debug)]
pub struct Unresolved {
    pub target: String,
    /// The notes titled `target`, when two or more are.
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
                "{} notes are titled {target}, so brain takes none of them; name one by its id or path:",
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

impl Index {
    /// The indexed note `target` names; an `Unresolved` error when it names none or several.
    pub fn resolve(&self, target: &str) -> anyhow::Result<Noted> {
        if let Some(noted) = self.lookup(target)? {
            return Ok(noted);
        }
        if let Some(noted) = self.lookup(&format!("{target}.md"))? {
            return Ok(noted);
        }
        // A room post is another session's message, which no title names.
        let mut st = self
            .conn
            .prepare("SELECT path, title FROM known WHERE path NOT LIKE 'rooms/%' ORDER BY path")?;
        let notes = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let wanted = fold(target);
        // A blank name is not the title of the notes that have a blank one.
        let same: Vec<&str> = notes
            .iter()
            .filter(|(_, title)| !wanted.trim().is_empty() && fold(title) == wanted)
            .map(|(path, _)| path.as_str())
            .collect();
        if let [path] = same[..] {
            return self.held(path);
        }
        // A path typed in another case or accent encoding, when it can only mean one note.
        let with_md = format!("{wanted}.md");
        let typed: Vec<&str> = notes
            .iter()
            .map(|(path, _)| path.as_str())
            .filter(|path| {
                let path = fold(path);
                path == wanted || path == with_md
            })
            .collect();
        if let ([], [path]) = (&same[..], &typed[..]) {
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

    /// The note at `path`, which was just read from the index.
    fn held(&self, path: &str) -> anyhow::Result<Noted> {
        self.lookup(path)?
            .ok_or_else(|| anyhow::anyhow!("{path} left the index while brain read it; try again"))
    }
}

/// The paths of the notes whose title or path holds most of the words of `wanted`, which is
/// folded. A word of one or two letters says too little to count.
fn near<'a>(notes: &'a [(String, String)], wanted: &str) -> Vec<&'a str> {
    let words: Vec<&str> = wanted
        .strip_suffix(".md")
        .unwrap_or(wanted)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .collect();
    let mut scored: Vec<(usize, &str)> = notes
        .iter()
        .filter_map(|(path, title)| {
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
