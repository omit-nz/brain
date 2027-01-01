//! The one door a script reads notes through: what the index shows the asker, and of that only
//! what `brain show` would read out to a model.

use std::path::Path;

use brain_index::Index;
use brain_index::store::Store;
use brain_note::sharing::named_private;
use brain_note::{Split, Vault, under};
use brain_platform::dirs::Dirs;
use sha2::{Digest, Sha256};

use crate::callers;
use crate::cli::read_out;
use crate::config::Config;
use crate::share;

#[derive(Debug, serde::Serialize)]
pub struct ScriptNote {
    pub id: String,
    pub path: String,
    pub title: String,
    /// The note's body, without its frontmatter.
    pub lines: Vec<String>,
    /// Of the whole file, so that any change to it reads as new.
    pub hash: String,
}

/// The notes under `folder`, for the tool `asking` that runs the script. A script is never the
/// person: it is held from what a model is held from, whoever started it.
pub fn notes(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    folder: &str,
    asking: Option<&str>,
) -> anyhow::Result<Vec<ScriptNote>> {
    let idx = Index::open(&dirs.data)?;
    idx.check(&config.vault)?;
    callers::resolve(&dirs.data, asking, false).apply(&idx)?;
    let save = share::save_folder(&Store::open(&dirs.data)?, vault)?;
    let mut notes = Vec::new();
    for (id, path, title) in idx.under_folder(folder)? {
        // A folder grant does not reach what is private inside it.
        let rel = Path::new(&path);
        if named_private(rel) || under(rel, &save) {
            continue;
        }
        let Some(text) = read_out(vault, false, &path)? else {
            continue;
        };
        notes.push(ScriptNote {
            id,
            path,
            title,
            lines: Split::parse(&text)
                .body
                .lines()
                .map(str::to_string)
                .collect(),
            hash: Sha256::digest(&text)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        });
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use brain_platform::clock::{Clock, SystemClock};
    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;
    use crate::daemon::writer_index;

    struct Made {
        _temp: tempfile::TempDir,
        dirs: Dirs,
        config: Config,
        vault: Vault,
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let path = Path::new(rel);
        if let Some(parent) = path.parent() {
            create_dir_private(&root.join(parent)).unwrap();
        }
        write_atomic(root, path, text.as_bytes(), Privacy::Private).unwrap();
    }

    /// An indexed vault holding `notes`.
    fn made(notes: &[(&str, &str)]) -> Made {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let (dirs, vault_root) = (Dirs::from_home(&root.join("home")), root.join("vault"));
        create_dir_private(&vault_root).unwrap();
        for (rel, text) in notes {
            put(&vault_root, rel, text);
        }
        let config = Config::new(vault_root.clone(), "riley".into());
        Config::update(&dirs, |_| {
            Ok(Config::new(vault_root.clone(), "riley".into()))
        })
        .unwrap();
        let vault = Vault::open(&vault_root).unwrap();
        let now = SystemClock.now();
        writer_index(&dirs, &vault, now)
            .unwrap()
            .reindex(&vault, now)
            .unwrap();
        Made {
            _temp: temp,
            dirs,
            config,
            vault,
        }
    }

    impl Made {
        fn paths(&self, folder: &str) -> Vec<String> {
            notes(&self.dirs, &self.config, &self.vault, folder, None)
                .unwrap()
                .into_iter()
                .map(|n| n.path)
                .collect()
        }
    }

    #[test]
    fn a_folder_lists_its_notes_and_no_others() {
        let m = made(&[
            ("meetings/a.md", "---\ntitle: A\n---\none\ntwo\n"),
            ("meetings/deep/b.md", "three\n"),
            ("meetings-old/c.md", "four\n"),
            ("d.md", "five\n"),
        ]);
        assert_eq!(m.paths("meetings"), ["meetings/a.md", "meetings/deep/b.md"]);
        let held = notes(&m.dirs, &m.config, &m.vault, "meetings", None).unwrap();
        assert_eq!(held[0].lines, ["one", "two"]);
        assert_eq!(held[0].title, "A");
        assert!(!held[0].id.is_empty());
        assert_ne!(held[0].hash, held[1].hash);
    }

    #[test]
    fn a_no_ai_note_never_reaches_a_script() {
        let m = made(&[
            ("meetings/a.md", "plain\n"),
            ("meetings/b.md", "#no-ai\nkept back\n"),
            ("meetings/c.md", "plain until later\n"),
        ]);
        // Changed since the index read it: the words read out are what is judged.
        put(&m.vault.root, "meetings/c.md", "#no-ai\nkept back\n");
        assert_eq!(m.paths("meetings"), ["meetings/a.md"]);
    }

    #[test]
    fn a_left_out_note_never_reaches_a_script() {
        let m = made(&[
            ("rooms/ops/a.md", "a post\n"),
            ("rooms/ops/b.md", "a post too\n"),
        ]);
        put(
            &m.vault.root,
            "rooms/ops/b.md",
            "---\ncopy_of: x\n---\na copy\n",
        );
        assert_eq!(m.paths("rooms"), ["rooms/ops/a.md"]);
    }
}
