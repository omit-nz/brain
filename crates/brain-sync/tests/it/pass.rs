//! What the folder tests share: a vault with one shared folder and its `sync.db`.

use std::fs;
use std::path::PathBuf;

use brain_note::Vault;
use brain_sync::folder::{Changed, Here, local_changes};
use brain_sync::{Local, State};
use brain_wire::Head;
use sha2::{Digest, Sha256};

use crate::support::LOG;

pub struct Pass {
    // Holds the folder for the test's life. Only the Unix tests read it.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub dir: tempfile::TempDir,
    pub vault: Vault,
    pub state: State,
    pub folder: PathBuf,
    pub here: Here,
}

pub fn pass() -> Pass {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("vault/team")).unwrap();
    let vault = Vault::open(&dir.path().join("vault")).unwrap();
    let state = State::open(&dir.path().join("sync.db")).unwrap();
    let folder = vault.root.join("team");
    state.set_folder(LOG, &folder).unwrap();
    // The log has been applied once, as it has by the time a folder is read.
    let head = Head {
        seq: 1,
        hash: [1; 32],
    };
    state.raise_high_water(LOG, head).unwrap();
    state.written(LOG, &[], Some(1)).unwrap();
    let here = Here {
        save: "team/saved".into(),
        computer: "Desk".into(),
    };
    Pass {
        dir,
        vault,
        state,
        folder,
        here,
    }
}

pub fn sha(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

impl Pass {
    pub fn changed(&self) -> Changed {
        local_changes(&self.state, &self.vault, &self.folder, &self.here).unwrap()
    }

    pub fn changes(&self) -> Vec<Local> {
        self.changed().changes
    }

    pub fn write(&self, path: &str, body: &str) {
        let at = self.folder.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, body).unwrap();
    }
}
