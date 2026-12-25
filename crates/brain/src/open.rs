//! The recent notes with something left open, which `due` names beside the review dates. A heading
//! is the only signal and nothing records that an item was settled, so each is named as one brain
//! cannot vouch for; a correction takes it off for good.

use std::path::Path;

use brain_index::{Index, Written};
use brain_note::{Split, Vault, prose};
use jiff::ToSpan;
use jiff::civil::Date;
use sha2::{Digest as _, Sha256};

/// How far back a note is looked at.
const DAYS: i64 = 14;
pub const SHOWN: usize = 5;

pub fn heading() -> String {
    format!(
        "Written in the last {DAYS} days with something left open. brain cannot tell whether it \
         has been settled since:"
    )
}

/// The recent notes with something left open, and how many recent ones could not be read to tell.
pub struct Open {
    pub notes: Vec<Written>,
    pub unread: usize,
}

impl Open {
    /// What to say of the notes that could not be read.
    pub fn unread_line(&self) -> Option<String> {
        match self.unread {
            0 => None,
            1 => Some("1 recent note could not be read.".into()),
            n => Some(format!("{n} recent notes could not be read.")),
        }
    }
}

/// `owner`'s kept notes of the last two weeks with a section headed open or waiting that nothing
/// overtakes, newest first. Copies of an AI tool's memory are never read.
/// With `judged`, one that reads as tagged no-ai now is left out, however it was indexed, and so
/// is one that no longer holds what was indexed; none is counted as unread.
pub fn notes(
    index: &Index,
    vault: &Vault,
    owner: &str,
    today: Date,
    judged: bool,
) -> anyhow::Result<Open> {
    let since = today.checked_sub(DAYS.days())?;
    let mut notes = index.written_since(owner, since, today)?;
    let mut unread = 0;
    notes.retain(|n| {
        let path = Path::new(&n.path);
        if vault.layout.is_memory(path) {
            return false;
        }
        match vault.read(path) {
            Ok(text) => {
                let split = Split::parse(&text);
                let held = judged
                    && (brain_note::kept_from_ai(&split)
                        || !index
                            .has_read(&n.path, &Sha256::digest(&text))
                            .unwrap_or(false));
                !held && left_open(split.body)
            }
            Err(_) => {
                // One gone since the index was made holds nothing any more.
                let gone = matches!(vault.root.join(path).try_exists(), Ok(false));
                unread += usize::from(!gone && !judged);
                false
            }
        }
    });
    Ok(Open { notes, unread })
}

/// Whether a heading outside code holds the word `open` or `waiting`.
fn left_open(body: &str) -> bool {
    prose(body).any(|line| {
        let head = line.trim_start_matches(' ');
        line.len() - head.len() <= 3
            && head
                .strip_prefix('#')
                .is_some_and(|rest| rest.trim_start_matches('#').starts_with([' ', '\t']))
            && head.split(|c: char| !c.is_alphanumeric()).any(|word| {
                ["open", "waiting"]
                    .iter()
                    .any(|w| word.eq_ignore_ascii_case(w))
            })
    })
}

#[cfg(test)]
mod tests {
    use brain_platform::clock::{Clock as _, SystemClock};
    use brain_platform::dirs::Dirs;
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;
    use crate::daemon;

    /// The index passed the note before it was tagged: what is read now decides for an app.
    #[test]
    fn a_note_tagged_since_it_was_indexed_is_not_left_open_for_an_app() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("vault");
        let data = home.path().join("data");
        create_dir_private(&root).unwrap();
        create_dir_private(&data).unwrap();
        let put = |text: &str| {
            let name = Path::new("feed.md");
            write_atomic(&root, name, text.as_bytes(), Privacy::Private).unwrap();
        };
        let clock = SystemClock;
        let today = clock.today();
        let note = format!("---\nowner: riley\ndate: {today}\n---\n# Feed\n\n## Open\n\nkelp\n");
        put(&note);
        let vault = Vault::open(&root).unwrap();
        let dirs = Dirs {
            config: home.path().join("config"),
            data: data.clone(),
            models: home.path().join("models"),
            bin: home.path().join("bin"),
        };
        let mut index = daemon::writer_index(&dirs, &vault, clock.now()).unwrap();
        index.reindex(&vault, clock.now()).unwrap();
        let listed = |judged| {
            let open = notes(&index, &vault, "riley", today, judged).unwrap();
            open.notes.len()
        };
        assert_eq!(listed(true), 1);
        put(&format!("{note}#no-ai\n"));
        assert_eq!((listed(true), listed(false)), (0, 1));
        // Edited since, tagged or not: what was indexed is all an app is answered from.
        put(&format!("{note}more\n"));
        assert_eq!((listed(true), listed(false)), (0, 1));
        // One that cannot be read is not counted for an app either.
        write_atomic(&root, Path::new("feed.md"), b"\xff", Privacy::Private).unwrap();
        let unread = |judged| {
            let open = notes(&index, &vault, "riley", today, judged).unwrap();
            open.unread
        };
        assert_eq!((unread(true), unread(false)), (0, 1));
    }
}
