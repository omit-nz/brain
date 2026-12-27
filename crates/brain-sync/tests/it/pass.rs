//! What the folder tests share: a vault with one shared folder, its `sync.db`, and the changes a
//! teammate's computer would send.

use std::fs;
use std::path::{Path, PathBuf};

use brain_note::Vault;
use brain_seal::{Act, ActorKind, Change};
use brain_sync::folder::{Arrived, Changed, Here, Judged, apply, local_changes};
use brain_sync::{Applied, Local, Pulled, State};
use brain_wire::{Head, Id};
use sha2::{Digest, Sha256};

use crate::support::{LOG, at};

/// 19 Dec 2026 12:34 UTC.
pub const AT: u64 = 1_797_683_640_000;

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
    let p = fresh();
    // The log has been applied once, as it has by the time a folder is read.
    let head = Head {
        seq: 1,
        hash: [1; 32],
    };
    p.state.raise_high_water(LOG, head).unwrap();
    p.state.written(LOG, &[], Some(1)).unwrap();
    p
}

/// A pass over a shared folder whose log nothing was applied of yet.
pub fn fresh() -> Pass {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("vault/team")).unwrap();
    let vault = Vault::open(&dir.path().join("vault")).unwrap();
    let state = State::open(&dir.path().join("sync.db")).unwrap();
    let folder = vault.root.join("team");
    state.set_folder(LOG, at(&vault.root, "team")).unwrap();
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

pub fn put(seq: u64, file: Id, path: &str, body: &str) -> Applied {
    applied(
        seq,
        Act::Put {
            file: file.0,
            base: None,
            blob: [0; 32],
            path: path.into(),
        },
        Some(body),
    )
}

pub fn moved(seq: u64, file: Id, path: &str) -> Applied {
    applied(
        seq,
        Act::Move {
            file: file.0,
            base: seq - 1,
            path: path.into(),
        },
        None,
    )
}

pub fn deleted(seq: u64, file: Id) -> Applied {
    applied(
        seq,
        Act::Delete {
            file: file.0,
            base: seq - 1,
        },
        None,
    )
}

pub fn applied(seq: u64, act: Act, body: Option<&str>) -> Applied {
    Applied {
        seq,
        device: Id([9; 16]),
        at_ms: AT,
        change: Change {
            actor: ActorKind::Unrecorded,
            act,
        },
        body: body.map(|b| b.as_bytes().to_vec()),
    }
}

pub fn pulled(applied: Vec<Applied>) -> Pulled {
    let cursor = applied.iter().map(|a| a.seq).max().unwrap_or(0);
    Pulled {
        applied,
        cursor,
        skipped: vec![],
        held: false,
        more: false,
    }
}

pub fn sha(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

impl Pass {
    /// Applies a pull as `log::pull` leaves it: the high water raised to what it read.
    pub fn arrive(&self, changes: Vec<Applied>) -> Arrived {
        let pulled = pulled(changes);
        let head = Head {
            seq: pulled.cursor,
            hash: [1; 32],
        };
        self.state.raise_high_water(LOG, head).unwrap();
        apply(
            &self.state,
            &self.vault,
            &self.folder,
            LOG,
            &pulled,
            &self.here,
        )
        .unwrap()
    }

    pub fn changed(&self) -> Changed {
        self.changed_as(|_| Judged::Clear)
    }

    /// What is found to send while the index says `judge` of each path.
    pub fn changed_as(&self, judge: fn(&Path) -> Judged) -> Changed {
        local_changes(
            &self.state,
            &self.vault,
            &self.folder,
            LOG,
            &self.here,
            &|path: &Path, _| judge(path),
        )
        .unwrap()
    }

    pub fn changes(&self) -> Vec<Local> {
        self.changed().changes
    }

    pub fn write(&self, path: &str, body: &str) {
        let at = self.folder.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, body).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.folder.join(path)).unwrap()
    }

    /// Every file under the shared folder, sorted.
    pub fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut dirs = vec![self.folder.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let at = entry.unwrap().path();
                if at.is_dir() {
                    dirs.push(at);
                } else {
                    let rel = at.strip_prefix(&self.folder).unwrap();
                    found.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }
}
