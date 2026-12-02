//! Who a note is: the files a pass finds matched to the records the store holds, in the spec's six
//! ordered steps. Each step takes only what earlier steps left.

use std::collections::{HashMap, HashSet};

use brain_platform::fs::FileId;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Under this size, bytes alone never move a record: blank daily notes would trade identities.
const SMALLEST_BY_BYTES: u64 = 64;

/// A record as the store holds it.
#[derive(Debug, Clone)]
pub struct Held {
    pub id: Uuid,
    /// `sha256:<hex>` of the path once a gone record's traces are purged.
    pub path: String,
    pub path_hashed: bool,
    pub file_hash: [u8; 32],
    pub file: Option<FileId>,
    pub here_last_pass: bool,
    /// The record's other ids.
    pub ids: Vec<Uuid>,
}

/// A file as the pass found it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub path: String,
    pub file_hash: [u8; 32],
    pub size: u64,
    pub file: Option<FileId>,
    pub frontmatter_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    SamePathSameHash,
    FrontmatterId,
    SameHashElsewhere,
    SameFileElsewhere,
    SamePath,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claimed {
    pub seen: usize,
    pub id: Uuid,
    pub step: Step,
}

/// The path a purged record holds in place of `path`.
pub fn hashed_path(path: &str) -> String {
    let digest = Sha256::digest(path.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// One `Claimed` per `seen`, in `seen` order. `known` is every id a record holds, of this source
/// or another, which no new record may take. `new_id` is asked for an id for each new record
/// whose file carries none of its own to give.
pub fn claim(
    held: &[Held],
    seen: &[Seen],
    known: &HashSet<Uuid>,
    mut new_id: impl FnMut() -> Uuid,
) -> Vec<Claimed> {
    let hashed: Vec<String> = seen.iter().map(|s| hashed_path(&s.path)).collect();
    // Where a record's path is, among the files seen: by its path, or by its path's hash.
    let mut seen_at: HashMap<&str, usize> = HashMap::new();
    for (i, s) in seen.iter().enumerate() {
        seen_at.insert(&s.path, i);
        seen_at.insert(&hashed[i], i);
    }
    let seen_at_record = |h: &Held| {
        seen_at
            .get(h.path.as_str())
            .copied()
            .filter(|&i| at(h, &seen[i], &hashed[i]))
    };
    let mut held_at: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut held_by_id: HashMap<Uuid, Vec<usize>> = HashMap::new();
    let mut held_by_file: HashMap<FileId, Vec<usize>> = HashMap::new();
    for (i, h) in held.iter().enumerate() {
        held_at.entry(&h.path).or_default().push(i);
        for id in std::iter::once(h.id).chain(h.ids.iter().copied()) {
            held_by_id.entry(id).or_default().push(i);
        }
        if let Some(file) = h.file {
            held_by_file.entry(file).or_default().push(i);
        }
    }
    let mut seen_by_file: HashMap<FileId, Vec<usize>> = HashMap::new();
    for (i, s) in seen.iter().enumerate() {
        if let Some(file) = s.file {
            seen_by_file.entry(file).or_default().push(i);
        }
    }
    let records_at = |i: usize| -> Vec<usize> {
        [seen[i].path.as_str(), hashed[i].as_str()]
            .iter()
            .flat_map(|p| held_at.get(p).into_iter().flatten().copied())
            .filter(|&h| at(&held[h], &seen[i], &hashed[i]))
            .collect()
    };

    let mut taken: HashSet<usize> = HashSet::new();
    let mut out: Vec<Option<Claimed>> = vec![None; seen.len()];

    // 1. The same path with the same file hash; of two records there, the one here last pass.
    for (s, file) in seen.iter().enumerate() {
        let mut here: Vec<usize> = records_at(s)
            .into_iter()
            .filter(|&h| !taken.contains(&h) && held[h].file_hash == file.file_hash)
            .collect();
        here.sort_by_key(|&h| !held[h].here_last_pass);
        if let Some(&h) = here.first() {
            give(&mut out, &mut taken, held, s, h, Step::SamePathSameHash);
        }
    }

    // 2. A frontmatter id that is a record's, carried by exactly one file, unless that file's path
    // is held by a record that was here on the last pass.
    let mut carriers: HashMap<Uuid, usize> = HashMap::new();
    for (s, f) in seen.iter().enumerate() {
        if let (None, Some(id)) = (out[s], f.frontmatter_id) {
            *carriers.entry(id).or_default() += 1;
        }
    }
    for s in 0..seen.len() {
        let Some(id) = seen[s]
            .frontmatter_id
            .filter(|id| out[s].is_none() && carriers[id] == 1)
        else {
            continue;
        };
        if records_at(s).iter().any(|&h| held[h].here_last_pass) {
            continue;
        }
        let record = held_by_id
            .get(&id)
            .into_iter()
            .flatten()
            .find(|h| !taken.contains(h));
        if let Some(&h) = record {
            give(&mut out, &mut taken, held, s, h, Step::FrontmatterId);
        }
    }

    // 3. The same file hash elsewhere, one file and one record, where the old path is empty or
    // that file has the record's identity. "Elsewhere" needs no check: step 1 kept a file with the
    // record's bytes at its path. A record follows the note's identity, not its bytes: when
    // another file carries the record's identity, that file is the note.
    let mut files_by_hash: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
    for s in 0..seen.len() {
        if out[s].is_some() {
            continue;
        }
        files_by_hash.entry(seen[s].file_hash).or_default().push(s);
    }
    let mut records_by_hash: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
    for h in (0..held.len()).filter(|h| !taken.contains(h)) {
        records_by_hash
            .entry(held[h].file_hash)
            .or_default()
            .push(h);
    }
    for s in 0..seen.len() {
        if out[s].is_some() {
            continue;
        }
        let hash = &seen[s].file_hash;
        let (&[_], Some(&[h])) = (
            files_by_hash[hash].as_slice(),
            records_by_hash.get(hash).map(Vec::as_slice),
        ) else {
            continue;
        };
        let (f, r) = (&seen[s], &held[h]);
        let same_file = r.file.is_some() && r.file == f.file;
        let note_is_elsewhere = r
            .file
            .and_then(|file| seen_by_file.get(&file))
            .is_some_and(|files| files.iter().any(|&t| t != s && out[t].is_none()));
        if f.size >= SMALLEST_BY_BYTES
            && (seen_at_record(r).is_none() || same_file)
            && !note_is_elsewhere
        {
            give(&mut out, &mut taken, held, s, h, Step::SameHashElsewhere);
        }
    }

    // 4. The same file identity elsewhere, where the old path is empty or holds other bytes: a
    // file there with the record's bytes was kept there by step 1, so the old path needs no check.
    for s in 0..seen.len() {
        let Some(file) = seen[s].file.filter(|_| out[s].is_none()) else {
            continue;
        };
        let record = held_by_file.get(&file).into_iter().flatten();
        let Some(&h) = record.into_iter().find(|h| !taken.contains(h)) else {
            continue;
        };
        if !at(&held[h], &seen[s], &hashed[s]) {
            give(&mut out, &mut taken, held, s, h, Step::SameFileElsewhere);
        }
    }

    // 5. The same path as a record that was here on the last pass.
    for s in 0..seen.len() {
        if out[s].is_some() {
            continue;
        }
        let record = records_at(s)
            .into_iter()
            .find(|&h| !taken.contains(&h) && held[h].here_last_pass);
        if let Some(h) = record {
            give(&mut out, &mut taken, held, s, h, Step::SamePath);
        }
    }

    // 6. A new record, with the file's own id when no record holds it and no new record took it.
    let mut used: HashSet<Uuid> = held
        .iter()
        .flat_map(|h| std::iter::once(h.id).chain(h.ids.iter().copied()))
        .chain(known.iter().copied())
        .collect();
    out.iter()
        .enumerate()
        .map(|(s, c)| {
            c.unwrap_or_else(|| {
                let id = match seen[s].frontmatter_id {
                    Some(id) if used.insert(id) => id,
                    _ => new_id(),
                };
                Claimed {
                    seen: s,
                    id,
                    step: Step::New,
                }
            })
        })
        .collect()
}

fn give(
    out: &mut [Option<Claimed>],
    taken: &mut HashSet<usize>,
    held: &[Held],
    s: usize,
    h: usize,
    step: Step,
) {
    taken.insert(h);
    out[s] = Some(Claimed {
        seen: s,
        id: held[h].id,
        step,
    });
}

/// Whether a record's path is the path of `seen`, whose path hashes to `hashed`.
fn at(record: &Held, seen: &Seen, hashed: &str) -> bool {
    if record.path_hashed {
        record.path == hashed
    } else {
        record.path == seen.path
    }
}
