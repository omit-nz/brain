//! A script plugin's two files, and the hash a person's yes holds for. The bytes that are hashed
//! are the bytes handed on, so what runs is what was said yes to.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, bail, ensure};
use brain_note::Vault;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{extension, share};

pub const MANIFEST: &str = "plugin.toml";
pub const SCRIPT: &str = "main.js";
/// No plugin a person can read over needs more.
const LARGEST: u64 = 256 * 1024;
/// As many as the window can show.
const MOST_FOLDERS: usize = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    api: u32,
    name: String,
    #[serde(default)]
    reads: Vec<String>,
    #[serde(default)]
    work: Vec<Work>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Work {
    Add,
}

#[derive(Debug)]
pub struct Loaded {
    pub name: String,
    /// The folders it may read, relative to the vault and spelled as the disk spells them.
    pub reads: Vec<String>,
    pub adds: bool,
    pub script: String,
    pub hash: String,
}

/// The plugin in `folder`, which is named for it. `save` is the vault's save folder.
pub fn load(vault: &Vault, save: &Path, folder: &Path) -> anyhow::Result<Loaded> {
    let manifest = text(&folder.join(MANIFEST))?;
    let script = text(&folder.join(SCRIPT))?;
    let read: Manifest =
        toml::from_str(&manifest).with_context(|| format!("reading {MANIFEST}"))?;
    ensure!(
        read.api == 1,
        "this brain runs plugins of api 1, not {}",
        read.api
    );
    ensure!(
        extension::plain(&read.name),
        "{:?} is not a plugin's name: small letters, digits and dashes",
        read.name
    );
    ensure!(
        folder
            .file_name()
            .is_some_and(|name| name == read.name.as_str()),
        "the plugin names itself {:?}, which is not its folder's name",
        read.name
    );
    ensure!(
        read.reads.len() <= MOST_FOLDERS,
        "a plugin reads at most {MOST_FOLDERS} folders"
    );
    let mut reads = Vec::new();
    for typed in &read.reads {
        // A full path could be re-pointed after the yes, by a link outside the notes.
        ensure!(
            !Path::new(typed).has_root(),
            "a plugin names its folders from the top of the notes folder, not {typed:?}"
        );
        let held = share::resolve(vault, save, typed)?;
        ensure!(
            !held.is_empty(),
            "a plugin reads folders, never the whole vault"
        );
        reads.push(held);
    }
    let mut hash = Sha256::new();
    for part in [&manifest, &script] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    Ok(Loaded {
        name: read.name,
        reads,
        adds: read.work.contains(&Work::Add),
        script,
        hash: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    })
}

fn text(path: &Path) -> anyhow::Result<String> {
    if brain_platform::fs::is_link(path) {
        bail!("{} is a link, which brain never follows", path.display());
    }
    // Opening a named pipe would wait for a writer.
    ensure!(
        std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()),
        "{} is not a file",
        path.display()
    );
    let mut held = String::new();
    File::open(path)
        .and_then(|file| file.take(LARGEST + 1).read_to_string(&mut held))
        .with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        held.len() as u64 <= LARGEST,
        "{} is larger than 256 KB",
        path.display()
    );
    Ok(held)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;

    const ASKS: &str =
        "api = 1\nname = \"follow-ups\"\nreads = [\"meetings/\"]\nwork = [\"add\"]\n";

    struct Made {
        _temp: tempfile::TempDir,
        vault: Vault,
        folder: PathBuf,
    }

    fn write(folder: &Path, name: &str, text: &str) {
        write_atomic(folder, Path::new(name), text.as_bytes(), Privacy::Private).unwrap();
    }

    fn made(manifest: &str) -> Made {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        for folder in ["meetings", "private", "inbox"] {
            create_dir_private(&root.join(folder)).unwrap();
        }
        let folder = temp.path().join("follow-ups");
        create_dir_private(&folder).unwrap();
        write(&folder, MANIFEST, manifest);
        write(&folder, SCRIPT, "export async function run() {}\n");
        Made {
            vault: Vault::open(&root).unwrap(),
            _temp: temp,
            folder,
        }
    }

    impl Made {
        fn load(&self) -> anyhow::Result<Loaded> {
            load(&self.vault, &self.vault.layout.inbox, &self.folder)
        }
    }

    #[test]
    fn a_manifest_says_what_is_granted() {
        let loaded = made(ASKS).load().unwrap();
        assert_eq!(loaded.name, "follow-ups");
        assert_eq!(loaded.reads, ["meetings"]);
        assert!(loaded.adds);
    }

    #[test]
    fn a_manifest_with_an_unknown_key_is_refused() {
        let why = made(&format!("{ASKS}ask = \"x\"\n")).load().unwrap_err();
        assert!(format!("{why:#}").contains("ask"), "{why:#}");
    }

    #[test]
    fn a_grant_brain_does_not_know_is_refused() {
        let asks = ASKS.replace("[\"add\"]", "[\"done\"]");
        assert!(made(&asks).load().is_err());
    }

    #[test]
    fn an_edit_to_either_file_changes_the_hash() {
        let m = made(ASKS);
        let mut last = m.load().unwrap().hash;
        for name in [MANIFEST, SCRIPT] {
            let held = fs::read_to_string(m.folder.join(name)).unwrap();
            write(&m.folder, name, &(held + "\n"));
            let now = m.load().unwrap().hash;
            assert_ne!(now, last, "{name}");
            last = now;
        }
    }

    #[test]
    fn a_folder_outside_the_vault_is_refused() {
        for reads in ["..", "/tmp", "private/", "inbox", ".", "nowhere"] {
            let asks = ASKS.replace("meetings/", reads);
            assert!(made(&asks).load().is_err(), "{reads:?}");
        }
    }

    #[test]
    fn a_manifest_for_another_folder_or_api_is_refused() {
        for asks in [
            ASKS.replace("follow-ups", "other"),
            ASKS.replace("api = 1", "api = 2"),
        ] {
            assert!(made(&asks).load().is_err(), "{asks}");
        }
    }

    #[test]
    fn a_name_that_is_not_plain_is_refused() {
        let m = made(&ASKS.replace("follow-ups", "Follow Ups"));
        let folder = m.folder.with_file_name("Follow Ups");
        create_dir_private(&folder).unwrap();
        for file in [MANIFEST, SCRIPT] {
            let held = fs::read_to_string(m.folder.join(file)).unwrap();
            write(&folder, file, &held);
        }
        assert!(load(&m.vault, &m.vault.layout.inbox, &folder).is_err());
    }

    #[test]
    fn a_file_too_large_is_refused() {
        let m = made(ASKS);
        write(&m.folder, SCRIPT, &"/".repeat(LARGEST as usize + 1));
        assert!(m.load().is_err());
    }

    /// A full path can be re-pointed by a link outside the notes after the yes.
    #[test]
    fn a_folder_typed_as_a_full_path_is_refused() {
        let m = made(ASKS);
        let full = m.vault.root.join("meetings");
        write(
            &m.folder,
            MANIFEST,
            &ASKS.replace("\"meetings/\"", &format!("'{}'", full.display())),
        );
        assert!(m.load().is_err());
    }

    /// A long list would run off the window, hiding what the yes is for.
    #[test]
    fn more_folders_than_a_window_shows_are_refused() {
        let many = ["\"meetings\""; 11].join(",");
        assert!(made(&ASKS.replace("\"meetings/\"", &many)).load().is_err());
    }
}
