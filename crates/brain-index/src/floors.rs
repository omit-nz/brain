//! The floors a vault's folders declare, as the store records them. A floor file is only a
//! request: the floor in force is the stricter of the file and what the person accepted, a file
//! changed since a pass last saw it reads as owner only until the next pass, and a floor file no
//! accepted record names is owner only until accepted. Nothing here writes a floor file.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path};

use anyhow::Context;
use brain_note::Vault;
use brain_note::floor::{self, FILE, Floor, Tier};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Index;

/// A floor file larger than this is not read: it is owner only.
const MAX_FILE: u64 = 64 * 1024;

/// A folder, as the vault names it (`/` separators, empty for the root), and the floor in force
/// for it and what is under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InForce {
    pub folder: String,
    pub floor: Floor,
}

/// What a floor file says as it stands on disk.
enum File {
    Missing,
    Present { hash: Vec<u8>, floor: Floor },
}

fn read_file(folder: &Path) -> File {
    let file = folder.join(FILE);
    let Ok(meta) = fs::symlink_metadata(&file) else {
        return File::Missing;
    };
    if meta.file_type().is_symlink() || meta.len() > MAX_FILE {
        let hash = Sha256::digest(format!("unreadable:{}", meta.len()).as_bytes()).to_vec();
        return File::Present {
            hash,
            floor: Floor::owner_only(),
        };
    }
    let Ok(bytes) = fs::read(&file) else {
        return File::Present {
            hash: Sha256::digest(b"unreadable").to_vec(),
            floor: Floor::owner_only(),
        };
    };
    let floor = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| floor::parse(text).ok())
        .unwrap_or_else(Floor::owner_only);
    File::Present {
        hash: Sha256::digest(&bytes).to_vec(),
        floor,
    }
}

fn list(l: &Option<Vec<String>>) -> Option<String> {
    l.as_ref()
        .map(|l| serde_json::to_string(l).unwrap_or_default())
}

fn unlist(text: Option<String>) -> Option<Vec<String>> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

fn floor_of(
    tier: Option<String>,
    providers: Option<String>,
    people: Option<String>,
    id: Option<String>,
) -> Floor {
    match tier.as_deref().and_then(Tier::parse) {
        Some(tier) => Floor {
            tier: Some(tier),
            providers: unlist(providers),
            people: unlist(people),
            id,
        },
        None => Floor::owner_only(),
    }
}

/// Every folder under `root` that holds a floor file, as vault-relative names. The walk skips what
/// the vault walk skips: dot folders and underscore folders.
fn folders_with_floor(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
        if fs::symlink_metadata(dir.join(FILE)).is_ok() {
            out.push(rel.to_string());
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if !is_dir || name.starts_with('.') || name.starts_with('_') {
                continue;
            }
            let rel = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            walk(&entry.path(), &rel, out);
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out
}

impl Index {
    /// The vault id and folder this index answers for, once a pass has named them.
    fn vault_here(&self) -> anyhow::Result<Option<(String, std::path::PathBuf)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT v.id, v.path FROM store.vaults v
                 WHERE v.id = (SELECT value FROM main.meta WHERE key = 'vault')",
                [],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(id, path)| (id, path.into())))
    }

    /// Records the floor files the vault holds now, and for each one an accepted record names the
    /// folder it is at. A file no longer there is forgotten; the accepted record is not.
    pub fn refresh_floors(&self, vault: &Vault) -> anyhow::Result<()> {
        if !self.floors {
            return Ok(());
        }
        let Some((id, _)) = self.vault_here()? else {
            return Ok(());
        };
        let found = folders_with_floor(&vault.root);
        let tx = self.conn.unchecked_transaction()?;
        let mut kept = HashSet::new();
        for folder in &found {
            let at = if folder.is_empty() {
                vault.root.clone()
            } else {
                vault.root.join(folder)
            };
            let File::Present { hash, floor } = read_file(&at) else {
                continue;
            };
            kept.insert(folder.clone());
            // A file's id binds the folder to the record only where the folder was not held
            // under another id: a hand edit cannot borrow a looser accepted record.
            let before: Option<Option<String>> = tx
                .query_row(
                    "SELECT id FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
                    params![id, folder],
                    |r| r.get(0),
                )
                .optional()?;
            let may_bind = match &before {
                None => true,
                Some(prior) => *prior == floor.id,
            };
            // The row keeps the id the folder was first seen under, so the next pass reads the
            // same edit the same way.
            let held = before.flatten().filter(|_| !may_bind).or(floor.id.clone());
            tx.execute(
                "INSERT INTO store.floor_seen(vault, folder, hash, id, tier, providers, people)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(vault, folder) DO UPDATE SET hash = excluded.hash, id = excluded.id,
                     tier = excluded.tier, providers = excluded.providers,
                     people = excluded.people",
                params![
                    id,
                    folder,
                    hash,
                    held,
                    floor.tier.map(Tier::as_str),
                    list(&floor.providers),
                    list(&floor.people),
                ],
            )?;
            if let (Some(fid), true) = (&floor.id, may_bind) {
                tx.execute(
                    "INSERT OR IGNORE INTO store.floor_paths(vault, id, folder)
                     SELECT ?1, id, ?3 FROM store.floors_accepted WHERE id = ?2",
                    params![id, fid, folder],
                )?;
            }
        }
        let stale: Vec<String> = {
            let mut st = tx.prepare("SELECT folder FROM store.floor_seen WHERE vault = ?1")?;
            st.query_map([&id], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?
        };
        for folder in stale.into_iter().filter(|f| !kept.contains(f)) {
            tx.execute(
                "DELETE FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
                params![id, folder],
            )?;
        }
        tx.commit()?;
        self.load_floored()
    }

    /// The person accepts the floor file in `folder` as it stands: its id names the record, which
    /// holds this floor from now on and every folder the id is seen at. A file with no id, or
    /// one that does not parse, is refused.
    pub fn accept_floor(&self, vault: &Vault, folder: &str) -> anyhow::Result<()> {
        if !self.floors {
            return Ok(());
        }
        anyhow::ensure!(
            Path::new(folder)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "{folder} is not a folder of the vault"
        );
        let at = if folder.is_empty() {
            vault.root.clone()
        } else {
            vault.root.join(folder)
        };
        let text = fs::read_to_string(at.join(FILE)).context("no floor file there")?;
        let parsed = floor::parse(&text)?;
        let id = parsed
            .id
            .clone()
            .context("the floor file holds no id; use brain floor set")?;
        let tier = parsed.tier.context("the floor file holds no tier")?;
        let Some((vault_id, _)) = self.vault_here()? else {
            anyhow::bail!("the index has not seen this vault yet");
        };
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO store.floors_accepted(id, tier, providers, people)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET tier = excluded.tier, providers = excluded.providers,
                                           people = excluded.people",
            params![
                id,
                tier.as_str(),
                list(&parsed.providers),
                list(&parsed.people)
            ],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO store.floor_paths(vault, id, folder) VALUES (?1, ?2, ?3)",
            params![vault_id, id, folder],
        )?;
        // What the person accepts is read afresh, whatever id the folder was held under.
        tx.execute(
            "DELETE FROM store.floor_seen WHERE vault = ?1 AND folder = ?2",
            params![vault_id, folder],
        )?;
        tx.commit()?;
        self.refresh_floors(vault)
    }

    /// The floors in force, one per folder that has any: the stricter of an accepted record for
    /// the folder and its file; a file changed since a pass saw it, or no record names, is owner
    /// only. Empty before a pass has named the vault, and while floors are off.
    pub fn floors_in_force(&self) -> anyhow::Result<Vec<InForce>> {
        if !self.floors {
            return Ok(Vec::new());
        }
        let Some((id, root)) = self.vault_here()? else {
            return Ok(Vec::new());
        };
        let mut folders: Vec<String> = Vec::new();
        let mut note = |f: String| {
            if !folders.contains(&f) {
                folders.push(f);
            }
        };
        let mut st = self
            .conn
            .prepare("SELECT folder FROM store.floor_seen WHERE vault = ?1")?;
        for f in st.query_map([&id], |r| r.get::<_, String>(0))? {
            note(f?);
        }
        let mut st = self
            .conn
            .prepare("SELECT folder FROM store.floor_paths WHERE vault = ?1")?;
        for f in st.query_map([&id], |r| r.get::<_, String>(0))? {
            note(f?);
        }
        // A floor file the store has not seen yet is unresolved, which is owner only.
        let unseen: HashSet<String> = folders_with_floor(&root)
            .into_iter()
            .filter(|f| !folders.contains(f))
            .collect();
        folders.extend(unseen.iter().cloned());
        let mut out = Vec::new();
        for folder in folders {
            let mut floor = Floor::open();
            let mut st = self.conn.prepare(
                "SELECT a.tier, a.providers, a.people, a.id FROM store.floor_paths p
                 JOIN store.floors_accepted a ON a.id = p.id
                 WHERE p.vault = ?1 AND p.folder = ?2",
            )?;
            let rows = st.query_map(params![id, folder], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            for row in rows {
                let (tier, providers, people, rid) = row?;
                floor = floor::strictest(&floor, &floor_of(tier, providers, people, rid));
            }
            if unseen.contains(&folder) {
                floor = floor::strictest(&floor, &Floor::owner_only());
            }
            let seen = self
                .conn
                .query_row(
                    "SELECT s.hash, s.id, s.tier, s.providers, s.people,
                            EXISTS (SELECT 1 FROM store.floor_paths p
                                    JOIN store.floors_accepted a ON a.id = p.id
                                    WHERE p.vault = s.vault AND p.folder = s.folder
                                      AND p.id = s.id)
                     FROM store.floor_seen s WHERE s.vault = ?1 AND s.folder = ?2",
                    params![id, folder],
                    |r| {
                        Ok((
                            r.get::<_, Vec<u8>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, bool>(5)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((hash, fid, tier, providers, people, accepted)) = seen {
                let at = if folder.is_empty() {
                    root.clone()
                } else {
                    root.join(&folder)
                };
                match read_file(&at) {
                    // Gone: the record alone holds.
                    File::Missing => {}
                    // Changed since the pass: unresolved until the next one.
                    File::Present { hash: now, .. } if now != hash => {
                        floor = floor::strictest(&floor, &Floor::owner_only());
                    }
                    File::Present { .. } if !accepted => {
                        floor = floor::strictest(&floor, &Floor::owner_only());
                    }
                    File::Present { .. } => {
                        floor = floor::strictest(&floor, &floor_of(tier, providers, people, fid));
                    }
                }
            }
            out.push(InForce { folder, floor });
        }
        Ok(out)
    }
}
