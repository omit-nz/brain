//! What the notes an import brought need looked at: notes with no source, an inbox left to age, links to
//! notes that are not there, the same note in two places, and how much is shared.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use brain_note::gate;
use brain_note::{Disclosure, Entry, Note, Place, Split, Value, Vault, kept_from_ai, rel_key};
use jiff::ToSpan;
use jiff::civil::Date;

use crate::inbox::Dest;

/// A list longer than this shows its first lines, then how many more.
const SHOWN: usize = 20;
const INBOX_DAYS: i64 = 14;

#[derive(Debug, Default)]
pub struct Report {
    pub missing_source: Vec<String>,
    pub old_inbox: Vec<String>,
    pub broken_links: Vec<String>,
    pub ghosts: Vec<String>,
    pub shared: usize,
    pub listed: usize,
    pub private: usize,
}

/// Read from the vault itself, so it is never staler than the files. Only the notes at the paths
/// in `scope` are reported on: a gap elsewhere in the vault is not the import's, and a link to any
/// note in the vault is not broken. Working memory is not expected to cite a source. For anyone
/// but the person, a note tagged `no-ai` is neither named nor counted.
pub fn report(dst: &Vault, today: Date, scope: &HashSet<String>, person: bool) -> Report {
    let mut r = Report::default();
    let mut held = HashSet::new();
    let cutoff = today.checked_sub(INBOX_DAYS.days()).unwrap_or(today);
    let mut stems = HashSet::new();
    let mut links = Vec::new();
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for entry in dst.walk() {
        let Entry::Note { rel, place } = entry else {
            continue;
        };
        let Ok(raw) = dst.read(&rel) else {
            continue;
        };
        let note = Note::parse(&rel, &raw, place);
        let split = Split::parse(&raw);
        let key = rel_key(&rel);
        if let Some(stem) = rel.file_stem() {
            stems.insert(stem.to_string_lossy().to_lowercase());
        }
        if let Some(name) = rel.file_name() {
            names
                .entry(name.to_string_lossy().to_string())
                .or_default()
                .push(key.clone());
        }
        if !person && kept_from_ai(&split) {
            held.insert(key);
            continue;
        }
        if !scope.contains(&key) {
            continue;
        }
        match note.disclosure {
            Disclosure::Shared => r.shared += 1,
            Disclosure::Listed => r.listed += 1,
            Disclosure::Private => r.private += 1,
        }
        if !dst.layout.is_memory(&rel) && !gate::facts(&note, &split).has_source {
            r.missing_source.push(key.clone());
        }
        if place == Place::Inbox {
            let date = split
                .fm
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|f| match f.get("date") {
                    Some(Value::Text(d)) => d.trim().parse::<Date>().ok(),
                    _ => None,
                });
            if date.is_some_and(|d| d < cutoff) {
                r.old_inbox.push(key.clone());
            }
        }
        links.extend(note.links.into_iter().map(|t| (key.clone(), t)));
    }
    r.broken_links = links
        .into_iter()
        .filter(|(_, t)| !stems.contains(t))
        .map(|(from, t)| format!("{from} -> [[{t}]]"))
        .collect();
    let mut ghosts: Vec<String> = names
        .into_values()
        .filter(|paths| {
            paths.iter().all(|p| !held.contains(p))
                && paths.iter().any(|p| scope.contains(p))
                && paths
                    .iter()
                    .any(|p| dst.layout.place(Path::new(p)) == Place::Inbox)
                && paths
                    .iter()
                    .any(|p| p.starts_with(&format!("{}/", Dest::Permanent.folder())))
        })
        .map(|paths| paths.join(" and "))
        .collect();
    ghosts.sort();
    r.ghosts = ghosts;
    r
}

fn section(f: &mut fmt::Formatter<'_>, title: &str, lines: &[String]) -> fmt::Result {
    writeln!(f, "{title} ({}):", lines.len())?;
    for l in lines.iter().take(SHOWN) {
        writeln!(f, "  {l}")?;
    }
    if lines.len() > SHOWN {
        writeln!(f, "  and {} more", lines.len() - SHOWN)?;
    }
    writeln!(f)
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        section(f, "notes missing a source", &self.missing_source)?;
        section(f, "inbox notes older than 14 days", &self.old_inbox)?;
        section(f, "broken links", &self.broken_links)?;
        section(f, "the same note in the inbox and kept", &self.ghosts)?;
        write!(
            f,
            "visibility in the files: {} say shared, {} listed, {} private",
            self.shared, self.listed, self.private
        )
    }
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;

    /// macOS and Windows disks ignore case: `Working-Memory/` is memory and `0-Inbox/` the inbox.
    #[test]
    fn layout_folders_are_read_in_any_case() {
        let dir = tempfile::tempdir().unwrap();
        let notes = [
            "Working-Memory/aside.md",
            "0-Inbox/twin.md",
            "3-permanent/twin.md",
        ];
        for path in notes {
            let path = Path::new(path);
            create_dir_private(&dir.path().join(path.parent().unwrap())).unwrap();
            write_atomic(dir.path(), path, b"no source\n", Privacy::Normal).unwrap();
        }
        let vault = Vault::open(dir.path()).unwrap();
        let scope = notes.iter().map(|p| p.to_string()).collect();
        let r = report(&vault, jiff::civil::date(2026, 11, 30), &scope, true);
        assert_eq!(r.missing_source, ["0-Inbox/twin.md", "3-permanent/twin.md"]);
        assert_eq!(r.ghosts, ["0-Inbox/twin.md and 3-permanent/twin.md"]);
    }
}
