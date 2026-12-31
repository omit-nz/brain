//! A pass: brings the store's records and the index in line with the vault. The store is the
//! truth and the index follows it: every write commits to the store before the index, so a pass
//! cut between the two leaves the index behind the store, and the next pass mends it first.
//!
//! A note whose size and time are as its record has them, with its index row in place, is not
//! read. Content goes in batches of 200, each committed to the store and then to the index, so a
//! killed pass keeps its whole batches and the next pass finishes the rest.

use brain_platform::fs::is_folder;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use brain_note::mark::{self, Mark};
use brain_note::sharing::Sharing;
use brain_note::{
    Audience, Disclosure, Entry, Layout, Note, Place, Skip, Vault, any_held_from, filter_named,
    rel_key,
};
use brain_platform::fs::{DirId, FileId, dir_id, file_id};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::caller_view::{NOT_HELD, filtered};
use crate::embed::{RECIPE, input};
use crate::identity::{Held, Seen, Step, claim, hashed_path};
use crate::vaults::Recognised;
use crate::{Index, store, vaults};

const BATCH: usize = 200;

/// The lines a person can tell brain something with, as the record's columns name them.
const LINES: [(&str, &str); 4] = [
    ("owner", "line_owner"),
    ("confirmed", "line_confirmed"),
    ("review", "line_review"),
    ("status", "line_status"),
];

#[derive(Debug, Default)]
pub struct Reindexed {
    /// What is wrong with the vault's mark, which the pass leaves as it is.
    pub mark_problem: Option<String>,
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    pub removed: usize,
    /// How many notes the four above are of, in the vault's root and in a folder of it: one moved
    /// and changed counts once, where it is now.
    pub in_root: usize,
    pub in_folders: usize,
    pub skipped: Vec<(String, Skip)>,
    /// Records owed a purge, gone or no longer shared, until `Store::mark_purged` says it was
    /// done: whatever was kept of their text elsewhere should go.
    pub gone: Vec<Uuid>,
    /// Those of `gone` whose confirmed words may still stand in the log or a copy: their purge is
    /// not done, so a later pass tries again.
    pub unscrubbed: Vec<Uuid>,
}

impl Reindexed {
    /// The changes the pass found. A note moved and changed is two.
    pub fn found(&self) -> usize {
        self.added + self.changed + self.moved + self.removed
    }

    fn count_place(&mut self, path: &str) {
        if path.contains('/') {
            self.in_folders += 1;
        } else {
            self.in_root += 1;
        }
    }
}

/// A folder by its path and identity, so one made again where another was is not the same. Where
/// `dir_id` gives none (as on exFAT, FAT, SMB, NFS and WebDAV) the path is all there is: one made
/// again under a running brain compares equal, and is marked only at the next start. Boxed, as an
/// `Index` is held by value.
#[derive(PartialEq)]
pub(crate) struct Marked(PathBuf, Option<DirId>);

impl Marked {
    fn at(root: &Path) -> Box<Marked> {
        Box::new(Marked(root.to_path_buf(), dir_id(root).ok().flatten()))
    }
}

/// The `meta` key of the names of notes that left search while their files could not be read: a
/// JSON list of `Unread`.
pub(crate) const UNREAD: &str = "unread";

#[derive(Serialize, Deserialize)]
struct Unread {
    note: String,
    path: String,
    title: String,
    corrects: bool,
}

/// Keeps the name of each row of `leaving`, before it goes, for as long as its file is there and
/// cannot be read, so that a write by that name still meets it (`Index::all_going_by`). A row a
/// filter is recorded to hold is passed over by every write, so its name is not kept.
fn keep_unread<'a>(
    tx: &Transaction<'_>,
    vault: &Vault,
    leaving: impl Iterator<Item = &'a Uuid>,
) -> anyhow::Result<()> {
    let was: Option<String> = tx
        .query_row(
            "SELECT value FROM main.meta WHERE key = ?1",
            [UNREAD],
            |r| r.get(0),
        )
        .optional()?;
    let mut names: Vec<Unread> = match &was {
        Some(list) => serde_json::from_str(list)?,
        None => Vec::new(),
    };
    let mut row = tx.prepare(&format!(
        "SELECT path, title, corrects IS NOT NULL FROM main.notes
         WHERE note = ?1 AND ({NOT_HELD})"
    ))?;
    for id in leaving {
        let note = id.to_string();
        let found = row.query_row([&note], |r| {
            Ok(Unread {
                note: note.clone(),
                path: r.get(0)?,
                title: r.get(1)?,
                corrects: r.get(2)?,
            })
        });
        names.extend(found.optional()?);
    }
    names.retain(|n| vault.unreadable(Path::new(&n.path)).is_some());
    let now = serde_json::to_string(&names)?;
    // Written only where it says something else, so a pass that changes nothing writes nothing.
    if was.as_deref().unwrap_or("[]") == now {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO main.meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [UNREAD, &now],
    )?;
    Ok(())
}

/// A record of this vault's home source, as the store holds it.
struct Record {
    id: Uuid,
    path: String,
    path_hashed: bool,
    file_hash: [u8; 32],
    words_hash: Vec<u8>,
    file: Option<FileId>,
    here: bool,
    missed: bool,
    size: i64,
    mtime_ns: i64,
    lines: [Option<String>; 4],
    ids: Vec<Uuid>,
    /// The shared folder it was last shown shared under.
    shown: Option<String>,
    /// The filters kept of its bytes, none where no pass has read them under any.
    filters: Option<String>,
}

/// Every record of one source, in rowid order, which `claim` breaks ties by. `NOT INDEXED`: the
/// path index would filter nothing here and sort every record through a temporary file.
const RECORDS_SQL: &str = "SELECT id, path, path_hashed, file_hash, words_hash, volume, file_id,
         birth_ns, here, missed, size, mtime_ns, line_owner, line_confirmed, line_review,
         line_status, shown_under, CAST(filters AS BLOB)
     FROM store.notes NOT INDEXED WHERE source = ?1 ORDER BY rowid";

/// The records of one source owed a purge. `NOT INDEXED`, as `RECORDS_SQL`.
const OWED_SQL: &str = "SELECT id FROM store.notes NOT INDEXED
     WHERE source = ?1 AND purge_owed_at IS NOT NULL ORDER BY id";

/// The records of one source that are gone and still owed a purge. `NOT INDEXED`, as `RECORDS_SQL`.
const GONE_OWED_SQL: &str = "SELECT id FROM store.notes NOT INDEXED
     WHERE source = ?1 AND here = 0 AND purge_owed_at IS NOT NULL ORDER BY id";

/// A file the walk found and the pass claims a record for.
enum Found {
    /// Size and time as its record has them, its index row in place: not read.
    Unread,
    Read {
        note: Box<Note>,
        place: Place,
        size: i64,
        mtime_ns: i64,
    },
}

pub(crate) fn stat(path: &Path) -> std::io::Result<(i64, i64)> {
    stat_of(&fs::metadata(path)?)
}

/// The size and time a row holds of the file `m` is of.
pub(crate) fn stat_of(m: &fs::Metadata) -> std::io::Result<(i64, i64)> {
    let mtime = m
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i64);
    Ok((m.len() as i64, mtime))
}

pub(crate) fn sha256(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// The list a record and its row keep of a note read now, which matched `matched`: those, and
/// every name of the list `had` that this brain does not know, so that it never unholds what a
/// newer one held. A list that cannot be read stays as it is.
fn kept_list(matched: &[&str], had: Option<&str>) -> String {
    let had = had.unwrap_or("[]");
    let Ok(names) = serde_json::from_str::<Vec<String>>(had) else {
        return had.to_owned();
    };
    let unknown = (names.iter())
        .map(String::as_str)
        .filter(|name| filter_named(name).is_none());
    serde_json::json!(matched.iter().copied().chain(unknown).collect::<Vec<_>>()).to_string()
}

/// What the note says it discloses: one a filter holds from a model is shared with no one, whatever
/// else it says, as `shared_notes` has it.
fn own_disclosure(note: &Note) -> Disclosure {
    if any_held_from(&note.filters, Audience::Model) {
        Disclosure::Private
    } else {
        note.disclosure
    }
}

/// The person's words: the title the note gives itself and its body. A title taken from the file
/// name is not counted, so a rename never reads as changed words.
fn words_hash(n: &Note) -> [u8; 32] {
    sha256(&format!(
        "{}\n{}",
        n.own_title.as_deref().unwrap_or(""),
        n.body
    ))
}

/// What a vector is made from; a title taken from the file name is counted, since the model saw it.
fn text_hash(n: &Note) -> [u8; 32] {
    sha256(&input(&n.title, &n.tags.join(" "), &n.body))
}

/// A test that kills a pass mid-batch sets this; release builds never read it.
fn abort_after() -> Option<usize> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("BRAIN_TEST_ABORT_AFTER_NOTES")
        .ok()?
        .parse()
        .ok()
}

/// A test that kills a pass at a named point sets `BRAIN_TEST_ABORT_AT`; release builds never do.
pub(crate) fn abort_at(point: &str) {
    if cfg!(debug_assertions) && std::env::var("BRAIN_TEST_ABORT_AT").as_deref() == Ok(point) {
        std::process::abort();
    }
}

/// The record's parsed value and raw line for each of `LINES`, as the note has them.
fn lines_of(n: &Note) -> Option<[(Option<String>, Option<String>); 4]> {
    let lines = n.lines.as_ref()?;
    Some([
        (n.owner.clone(), lines.owner.clone()),
        (n.confirmed.map(|d| d.to_string()), lines.confirmed.clone()),
        (n.review.map(|d| d.to_string()), lines.review.clone()),
        (n.status.clone(), lines.status.clone()),
    ])
}

impl Index {
    pub fn reindex(&mut self, vault: &Vault, now: Timestamp) -> anyhow::Result<Reindexed> {
        // P1. A vault folder that is gone would read as a vault with no notes and lose them all.
        anyhow::ensure!(
            is_folder(&vault.root),
            "the vault folder {} is not there; the index is left as it was",
            vault.root.display()
        );
        let today = now.to_zoned(TimeZone::system()).date();
        let abort_after = abort_after();
        let (vault_id, source) = self.vault_row(&vault.root)?;
        let mark_problem = self.mark(&vault.root, &vault_id)?;
        self.belong_to(&vault_id)?;
        // The folder as it was when the pass began.
        let sharing = self.sharing(&vault_id)?;
        let shown_as = |path: &str, own: Disclosure| {
            let folder = sharing.shared.as_ref()?;
            (sharing.effective(Path::new(path), own) == Disclosure::Shared)
                .then(|| folder.to_string_lossy().into_owned())
        };
        // What is shared as the index stands, a folder chosen since the last pass included, kept in
        // the records before the mend: they outlive the rows and the setting.
        self.conn.execute(
            "UPDATE store.notes SET shown_under = v.shared_folder FROM store.vaults v
             WHERE v.id = ?1 AND shown_under IS NOT v.shared_folder
               AND store.notes.id IN (SELECT note FROM shared_notes)",
            [&vault_id],
        )?;
        let indexed_before: HashMap<String, Disclosure> = self
            .pairs(
                "SELECT note, CASE WHEN filtered(filters) THEN 'private' ELSE disclosure END FROM main.notes",
            )?
            .into_iter()
            .map(|(note, own)| (note, Disclosure::parse(&own)))
            .collect();
        self.mend(vault)?;
        let records = self.records(source)?;
        let indexed: HashSet<(String, String)> = self.pairs("SELECT note, path FROM main.notes")?;
        let rules: Option<String> = self
            .conn
            .query_row("SELECT value FROM main.meta WHERE key = 'rules'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let rules_current = rules == Some(brain_note::RULES.to_string());

        // A record missed once is still here, so a skip keeps it too; where a new file took its
        // path, the record that file has wins.
        let mut here_at: HashMap<&str, usize> = HashMap::new();
        for (i, r) in records.iter().enumerate() {
            if r.here && !r.path_hashed && (!r.missed || !here_at.contains_key(r.path.as_str())) {
                here_at.insert(&r.path, i);
            }
        }
        let mut out = Reindexed {
            mark_problem,
            ..Reindexed::default()
        };
        // Records the walk saw but left as they are (W1 to W3), the ones of those leaving search,
        // and the ones whose confirmed words go.
        let mut untouched: HashSet<usize> = HashSet::new();
        let mut unsearched: Vec<Uuid> = Vec::new();
        let mut unworded: Vec<Uuid> = Vec::new();
        let mut seen: Vec<Seen> = Vec::new();
        let mut found: Vec<Found> = Vec::new();

        for entry in vault.walk() {
            let (rel, place) = match entry {
                Entry::Skipped { rel, why } => {
                    let key = rel_key(&rel);
                    match why {
                        // W1. A folder that failed to read keeps the records under it.
                        Skip::Unreadable(_) => {
                            let folder = format!("{key}/");
                            untouched.extend(
                                here_at
                                    .iter()
                                    .filter(|(p, _)| **p == key || p.starts_with(&folder))
                                    .map(|(_, i)| *i),
                            );
                        }
                        // W2.
                        _ => {
                            if let Some(&i) = here_at.get(key.as_str()) {
                                untouched.insert(i);
                                unsearched.push(records[i].id);
                            }
                        }
                    }
                    out.skipped.push((key, why));
                    continue;
                }
                Entry::Note { rel, place } => (rel, place),
            };
            let key = rel_key(&rel);
            let at = here_at.get(key.as_str()).copied();
            let path = vault.root.join(&rel);
            // W1. A note that only failed to read this time keeps its record: a locked or briefly
            // unreadable file is not a deleted one.
            let (size, mtime_ns) = match stat(&path) {
                Ok(s) => s,
                Err(e) => {
                    untouched.extend(at);
                    out.skipped.push((key, Skip::Unreadable(e.to_string())));
                    continue;
                }
            };
            // W4.
            if let Some(i) = at
                && rules_current
                && records[i].filters.is_some()
                && records[i].size == size
                && records[i].mtime_ns == mtime_ns
                && indexed.contains(&(records[i].id.to_string(), key.clone()))
            {
                seen.push(Seen {
                    path: key,
                    file_hash: records[i].file_hash,
                    size: size as u64,
                    file: records[i].file,
                    frontmatter_id: None,
                });
                found.push(Found::Unread);
                continue;
            }
            match vault.read(&rel) {
                Err(why) => {
                    if let Some(i) = at {
                        untouched.insert(i);
                        if !matches!(why, Skip::Unreadable(_)) {
                            unsearched.push(records[i].id);
                        }
                    }
                    out.skipped.push((key, why));
                }
                Ok(raw) => {
                    // W3. Working memory is where brain's copies of an assistant's memory land;
                    // one holding a secret is never searched, and the words confirmed in it go.
                    // A room copy is its original's words again, in another room.
                    if let Some(why) = vault.left_out(&rel, &raw) {
                        if let Some(i) = at {
                            untouched.insert(i);
                            unsearched.push(records[i].id);
                            if why == Skip::Credential {
                                unworded.push(records[i].id);
                            }
                        }
                        out.skipped.push((key, why));
                        continue;
                    }
                    // W5.
                    let note = Note::parse(&rel, &raw, place);
                    seen.push(Seen {
                        path: key,
                        file_hash: note.hash,
                        size: size as u64,
                        file: file_id(&path).ok().flatten(),
                        frontmatter_id: note.id,
                    });
                    found.push(Found::Read {
                        note: Box::new(note),
                        place,
                        size,
                        mtime_ns,
                    });
                }
            }
        }

        let candidates: Vec<usize> = (0..records.len())
            .filter(|i| !untouched.contains(i))
            .collect();
        let held: Vec<Held> = candidates
            .iter()
            .map(|&i| {
                let r = &records[i];
                Held {
                    id: r.id,
                    path: r.path.clone(),
                    path_hashed: r.path_hashed,
                    file_hash: r.file_hash,
                    file: r.file,
                    here_last_pass: r.here && !r.missed,
                    ids: r.ids.clone(),
                }
            })
            .collect();
        let record_of: HashMap<Uuid, usize> =
            records.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let taken: HashSet<Uuid> = {
            let mut st = self
                .conn
                .prepare("SELECT id FROM store.notes UNION SELECT id FROM store.ids")?;
            let ids = st.query_map([], |r| r.get::<_, String>(0))?;
            ids.filter_map(|id| id.ok()?.parse().ok()).collect()
        };
        let claims = claim(&held, &seen, &taken, Uuid::now_v7);
        let claimed: HashSet<Uuid> = claims
            .iter()
            .filter(|c| c.step != Step::New)
            .map(|c| c.id)
            .collect();
        let at = now.to_string();

        // The records nothing saw go first, missed and then gone, so they give up their paths. Then
        // every move, in two phases, so a swap or a rotation never meets a path still held.
        let moves: Vec<(usize, usize)> = claims
            .iter()
            .filter(|c| c.step != Step::New)
            .map(|c| (record_of[&c.id], c.seen))
            .filter(|&(r, s)| {
                let r = &records[r];
                !r.here || r.missed || r.path != seen[s].path
            })
            .collect();
        let missed: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&i| !claimed.contains(&records[i].id) && records[i].here)
            .collect();
        let tx = self.conn.transaction()?;
        // What the filters matched was read from bytes this pass did not take, so a verdict that
        // does not hold the note says nothing of the file that is there now, at the record's path
        // or, renamed, at another. The record and the row that stays in search both lose it; the
        // next read writes them again. One that holds the note stays until a read says otherwise.
        let unread: HashSet<FileId> = (out.skipped.iter())
            .filter_map(|(path, _)| file_id(&vault.root.join(path)).ok().flatten())
            .collect();
        let unjudged: Vec<String> = (records.iter().enumerate())
            .filter(|(i, r)| untouched.contains(i) || r.file.is_some_and(|f| unread.contains(&f)))
            .map(|(_, r)| r.id.to_string())
            .collect();
        for id in &unjudged {
            tx.execute(
                "UPDATE store.notes SET filters = NULL WHERE id = ?1 AND NOT filtered(filters)",
                [id],
            )?;
        }
        for &i in &missed {
            let (rec, id) = (&records[i], records[i].id.to_string());
            if rec.missed {
                tx.execute(
                    "UPDATE store.notes SET here = 0, missed = 0, gone_at = ?1, shown_under = NULL
                     WHERE id = ?2",
                    params![at, id],
                )?;
                owe(&tx, &rec.id, &at)?;
                tx.execute("DELETE FROM store.confirmed_words WHERE note = ?1", [&id])?;
                history(&tx, &id, &at, "gone", Some(&rec.path), None)?;
            } else {
                tx.execute("UPDATE store.notes SET missed = 1 WHERE id = ?1", [&id])?;
                out.removed += 1;
                out.count_place(&rec.path);
            }
        }
        for &(r, _) in &moves {
            tx.execute(
                "UPDATE store.notes SET path = char(0) || id WHERE id = ?1",
                [records[r].id.to_string()],
            )?;
        }
        let mut moved_notes = HashSet::new();
        for &(r, s) in &moves {
            let (rec, to) = (&records[r], &seen[s].path);
            let id = rec.id.to_string();
            tx.execute(
                "UPDATE store.notes SET path = ?1, path_hashed = 0, here = 1, missed = 0
                 WHERE id = ?2",
                params![to, id],
            )?;
            if !rec.here {
                history(&tx, &id, &at, "returned", None, Some(to))?;
            }
            let place = if rec.path_hashed {
                hashed_path(to)
            } else {
                to.clone()
            };
            if rec.path != place {
                history(&tx, &id, &at, "moved", Some(&rec.path), Some(to))?;
                out.moved += 1;
                out.count_place(to);
                moved_notes.insert(r);
            }
        }
        for id in &unworded {
            tx.execute(
                "DELETE FROM store.confirmed_words WHERE note = ?1",
                [id.to_string()],
            )?;
        }
        // A purge for what leaves sharing is owed here, in the write that moves the record and
        // before the index follows: what was shown shared and, as its file and place now are,
        // would not be shared under that folder.
        for c in claims.iter().filter(|c| c.step != Step::New) {
            let r = &records[record_of[&c.id]];
            let path = &seen[c.seen].path;
            let own = match &found[c.seen] {
                Found::Read { note, .. }
                    if filtered(Some(&kept_list(&note.filters, r.filters.as_deref()))) =>
                {
                    Disclosure::Private
                }
                Found::Read { note, .. } => own_disclosure(note),
                Found::Unread => indexed_before
                    .get(&c.id.to_string())
                    .copied()
                    .unwrap_or(Disclosure::Private),
            };
            if r.shown.as_ref().is_some_and(|folder| {
                let then = Sharing {
                    shared: Some(folder.into()),
                    save: sharing.save.clone(),
                };
                then.effective(Path::new(path), own) != Disclosure::Shared
            }) {
                owe(&tx, &c.id, &at)?;
            }
            let now = shown_as(path, own);
            if r.shown != now {
                show(&tx, &c.id, now.as_deref())?;
            }
        }
        // A note leaving search leaves sharing. A copy found to hold a secret owes a purge whether
        // it was shared or not, since the traces may hold the secret: once, while its row is there.
        for id in &unsearched {
            let shown = records[record_of[id]].shown.is_some();
            if shown || unworded.contains(id) && indexed_before.contains_key(&id.to_string()) {
                owe(&tx, id, &at)?;
                show(&tx, id, None)?;
            }
        }
        tx.commit()?;
        abort_at("store-committed");

        let tx = self.conn.transaction()?;
        let leaving = missed.iter().map(|&i| &records[i].id).chain(&unsearched);
        // Read and then written: the index's write is had first, so another writer is waited for.
        // Not `brain.db`'s too, so `BEGIN IMMEDIATE` is not used.
        tx.execute("UPDATE main.meta SET value = value WHERE 0", [])?;
        keep_unread(&tx, vault, leaving)?;
        brain_platform::fs::wait_at_gate("BRAIN_TEST_UNREAD_READ_GATE");
        // A moved note's row goes too: what it discloses was read at its old path, and the batches
        // write it again.
        let moved = moves.iter().map(|&(r, _)| &records[r].id);
        for id in missed
            .iter()
            .map(|&i| &records[i].id)
            .chain(&unsearched)
            .chain(moved)
        {
            tx.execute("DELETE FROM main.notes WHERE note = ?1", [id.to_string()])?;
        }
        // The row loses the verdict after its record has: a pass cut between the two is mended.
        for id in &unjudged {
            tx.execute(
                "UPDATE main.notes SET filters = NULL WHERE note = ?1 AND NOT filtered(filters)",
                [id],
            )?;
        }
        tx.commit()?;
        // A gone note's confirmed words left the store with the write that marked it. They are
        // followed out of the WAL and the daily copies until its purge is marked done, so a pass
        // cut after that write is made good by the next.
        let gone = self.ids(GONE_OWED_SQL, source)?;
        // A note's words and path leave the WAL too, not only its table.
        if !missed.is_empty() || !unsearched.is_empty() || !gone.is_empty() {
            crate::db::forget_wal(&self.conn, "main")?;
            let emptied = crate::db::wal_emptied(&self.conn, "store")?;
            // And the copies, once the record has committed: a restore never brings them back.
            let scrubbed = [&gone[..], &unworded].concat();
            let mut clean = emptied;
            if !scrubbed.is_empty()
                && let Err(e) = crate::scrub::confirmed_words(&self.data, &scrubbed)
            {
                eprintln!("brain: could not finish scrubbing daily copies: {e:#}");
                clean = false;
            }
            if !clean {
                out.unscrubbed = gone;
            }
        }

        let model: Option<String> = self
            .conn
            .query_row("SELECT value FROM main.meta WHERE key = 'model'", [], |r| {
                r.get(0)
            })
            .optional()?;
        let work: Vec<_> = claims
            .iter()
            .filter(|c| matches!(found[c.seen], Found::Read { .. }))
            .collect();
        let mut written = 0;
        for chunk in work.chunks(BATCH) {
            let tx = self.conn.transaction()?;
            for c in chunk {
                let Found::Read {
                    note,
                    size,
                    mtime_ns,
                    ..
                } = &found[c.seen]
                else {
                    continue;
                };
                let file = (*size, *mtime_ns, seen[c.seen].file);
                match record_of.get(&c.id).filter(|_| c.step != Step::New) {
                    None => {
                        insert(
                            &tx,
                            source,
                            c.id,
                            &seen[c.seen].path,
                            note,
                            file,
                            today,
                            &at,
                        )?;
                        let now = shown_as(&seen[c.seen].path, own_disclosure(note));
                        show(&tx, &c.id, now.as_deref())?;
                        out.added += 1;
                        out.count_place(&seen[c.seen].path);
                    }
                    Some(&r) => {
                        if records[r].file_hash != note.hash {
                            out.changed += 1;
                            if !moved_notes.contains(&r) {
                                out.count_place(&seen[c.seen].path);
                            }
                        }
                        let list = kept_list(&note.filters, records[r].filters.as_deref());
                        update(&tx, &records[r], note, &list, file, today, &at)?;
                    }
                }
            }
            tx.commit()?;
            let tx = self.conn.transaction()?;
            for c in chunk {
                let Found::Read {
                    note,
                    place,
                    size,
                    mtime_ns,
                } = &found[c.seen]
                else {
                    continue;
                };
                let row = (c.id, *place, *size, *mtime_ns);
                let had = (record_of.get(&c.id)).and_then(|&r| records[r].filters.as_deref());
                let list = kept_list(&note.filters, had);
                index_row(&tx, row, &seen[c.seen].path, note, &list, model.as_deref())?;
                written += 1;
                if abort_after == Some(written) {
                    std::process::abort();
                }
            }
            tx.commit()?;
        }

        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM main.skipped
             WHERE path NOT IN (SELECT path FROM main.notes WHERE embedded = -1)",
            [],
        )?;
        for (path, why) in &out.skipped {
            tx.execute(
                "INSERT INTO main.skipped(path, why) VALUES (?1, ?2)
                 ON CONFLICT(path) DO UPDATE SET why = excluded.why",
                params![path, why.describe()],
            )?;
        }
        // Every row was read under these rules, lost above what it was read to match, or holds its
        // note; a record with no verdict is read again until it can be: one file that cannot be
        // read holds back no other.
        tx.execute(
            "INSERT INTO main.meta(key, value) VALUES ('rules', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [brain_note::RULES.to_string()],
        )?;
        tx.commit()?;

        // Those owed a purge: gone, or no longer shared.
        out.gone = self.ids(OWED_SQL, source)?;
        self.refresh_floors(vault)?;
        Ok(out)
    }

    /// The store's id of the vault at `root` and its home source, made the first time (P2). A
    /// record of another vault is never walked here, so never marked gone.
    fn vault_row(&mut self, root: &Path) -> anyhow::Result<(String, i64)> {
        // A folder brain cannot tell is asked about before `brain.db`'s write is had: telling
        // may read every note under it, and a pass that fails so is tried every few seconds, so
        // each other writer would wait on it, `status` marking the question said among them. An
        // answer given while it reads is taken by the look under the write below.
        // Every folder this look does not ask about is looked at again under the write, which
        // decides; that look takes the notes this one read rather than reading them again.
        let read = vaults::Read::new();
        if let Some(doubt) = vaults::doubt_unheld(&self.conn, "store", root, &read)? {
            return Err(vaults::Doubted(vaults::question(root, &doubt)).into());
        }
        let tx = self.conn.transaction()?;
        // Read and then written: `brain.db`'s write is had first, so another writer is waited
        // for. Not `cache.db`'s too, which past sessions take after `brain.db`'s.
        tx.execute("UPDATE store.vaults SET id = id WHERE 0", [])?;
        let mut remark = None;
        let vault = match vaults::look_sharing(&tx, "store", root, &read)? {
            Recognised::Known(id) => id,
            Recognised::Rebind(id) => {
                vaults::move_to(&tx, "store", &id, root)?;
                id
            }
            Recognised::New { id } => {
                let mark = mark::read(root).ok().flatten();
                // A mark that names a vault brain holds elsewhere came with a copy of its folder,
                // which takes a mark of its own.
                let copied = mark.filter(|m| Some(m.id) != id);
                let mark = mark.map(|m| Mark {
                    id: id.unwrap_or_else(Uuid::now_v7),
                    made: m.made,
                });
                let vault = new_vault(&tx, "store", root, mark)?;
                remark = mark.filter(|_| copied.is_some());
                vault
            }
            Recognised::Ask(doubt) => {
                return Err(vaults::Doubted(vaults::question(root, &doubt)).into());
            }
        };
        vaults::refresh(&tx, "store", &vault, root)?;
        let source: i64 = tx.query_row(
            "SELECT id FROM store.sources WHERE vault = ?1 AND kind = 'home'",
            [&vault],
            |r| r.get(0),
        )?;
        tx.commit()?;
        if let Some(mark) = remark {
            self.marked = Some(Marked::at(root));
            brain_platform::fs::wait_at_gate("BRAIN_TEST_REMARK_GATE");
            // Best effort: a mark that stays as it was is said by `mark`.
            let _ = mark::rewrite(root, &mark);
        }
        Ok((vault, source))
    }

    /// Writes the vault's mark when the folder has none, and says what is wrong with one that is
    /// there: it is never repaired, and never stops a pass. A folder this index has last seen a
    /// good mark in, or has written one in, is not given one again: a delete of the folder takes
    /// `.brain` like any file, and writing it back leaves a folder that cannot be removed.
    fn mark(&mut self, root: &Path, vault: &str) -> anyhow::Result<Option<String>> {
        let here = Marked::at(root);
        let read = mark::read(root);
        if !matches!(read, Ok(None)) {
            // A mark that cannot be read is for the person to take out, and then one is written.
            self.marked = read.is_ok().then_some(here);
            return Ok(vaults::mark_problem(root, vault));
        }
        if self.marked.as_ref() == Some(&here) {
            return Ok(None);
        }
        let made: bool = self.conn.query_row(
            "SELECT made FROM store.vaults WHERE id = ?1",
            [vault],
            |r| r.get(0),
        )?;
        let mark = Mark {
            id: vault.parse()?,
            made,
        };
        Ok(match mark::write(root, &mark) {
            Ok(()) => {
                self.marked = Some(here);
                None
            }
            Err(e) => Some(format!(
                "brain could not write .brain in {}: {e}; it goes on without it",
                root.display()
            )),
        })
    }

    /// Makes the index the vault's, dropping every row of another vault in the same transaction
    /// (P3): a file with the same path, size and time would otherwise never be read again.
    fn belong_to(&mut self, vault: &str) -> anyhow::Result<()> {
        let held: Option<String> = self
            .conn
            .query_row("SELECT value FROM main.meta WHERE key = 'vault'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if held.as_deref() == Some(vault) {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM main.notes", [])?;
        tx.execute("DELETE FROM main.skipped", [])?;
        tx.execute("DELETE FROM main.meta WHERE key = ?1", [UNREAD])?;
        tx.execute(
            "INSERT INTO main.meta(key, value) VALUES ('vault', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [vault],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Drops every index row its record does not stand behind (P4): no record, one gone or
    /// missed, or one at another path, with another size or time, or with another verdict of the
    /// filters. A pass cut after the store's commit leaves such rows, and this is where they mend.
    /// A record with no verdict takes its row's first, so that row stays for the person where its
    /// note still cannot be read. The name of a missed record's row is kept before it goes.
    fn mend(&mut self, vault: &Vault) -> anyhow::Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE main.notes SET filters = NULL WHERE filters IS NOT NULL AND EXISTS (
                 SELECT 1 FROM store.notes s WHERE s.id = main.notes.note AND s.filters IS NULL)",
            [],
        )?;
        let missed = tx
            .prepare(
                "SELECT n.note FROM main.notes n JOIN store.notes s ON s.id = n.note
                 WHERE s.missed != 0",
            )?
            .query_map([], |r| crate::record_id(r, 0))?
            .collect::<Result<Vec<_>, _>>()?;
        // Only a pass cut short leaves such a row; the end of this pass looks at the names anyway.
        if !missed.is_empty() {
            keep_unread(&tx, vault, missed.iter())?;
        }
        tx.execute(
            "DELETE FROM main.notes WHERE NOT EXISTS (
                 SELECT 1 FROM store.notes s
                 WHERE s.id = main.notes.note AND s.here = 1 AND s.missed = 0
                   AND s.path = main.notes.path AND s.size = main.notes.size
                   AND s.mtime_ns = main.notes.mtime_ns AND s.filters IS main.notes.filters)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn records(&self, source: i64) -> anyhow::Result<Vec<Record>> {
        let mut ids: HashMap<String, Vec<Uuid>> = HashMap::new();
        let mut st = self.conn.prepare(
            "SELECT i.note, i.id FROM store.ids i JOIN store.notes n ON n.id = i.note
             WHERE n.source = ?1",
        )?;
        for row in st.query_map([source], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (note, id) = row?;
            ids.entry(note).or_default().extend(id.parse::<Uuid>().ok());
        }
        let mut st = self.conn.prepare(RECORDS_SQL)?;
        let rows = st.query_map([source], |r| {
            let id: String = r.get(0)?;
            let hash: Vec<u8> = r.get(3)?;
            Ok((
                id,
                Record {
                    id: Uuid::nil(),
                    path: r.get(1)?,
                    path_hashed: r.get(2)?,
                    file_hash: hash.try_into().unwrap_or([0; 32]),
                    words_hash: r.get(4)?,
                    file: store::file_from_columns(r.get(5)?, r.get(6)?, r.get(7)?),
                    here: r.get(8)?,
                    missed: r.get(9)?,
                    size: r.get(10)?,
                    mtime_ns: r.get(11)?,
                    lines: [r.get(12)?, r.get(13)?, r.get(14)?, r.get(15)?],
                    ids: Vec::new(),
                    shown: r.get(16)?,
                    filters: (r.get::<_, Option<Vec<u8>>>(17)?)
                        .map(|list| String::from_utf8_lossy(&list).into_owned()),
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, mut rec) = row?;
            rec.id = id.parse()?;
            rec.ids = ids.remove(&id).unwrap_or_default();
            out.push(rec);
        }
        Ok(out)
    }

    fn pairs(&self, sql: &str) -> anyhow::Result<HashSet<(String, String)>> {
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The record ids `sql` gives for `source`.
    fn ids(&self, sql: &str, source: i64) -> anyhow::Result<Vec<Uuid>> {
        let mut st = self.conn.prepare(sql)?;
        st.query_map([source], |r| r.get::<_, String>(0))?
            .map(|id| Ok(id?.parse()?))
            .collect()
    }
}

/// Keeps the shared folder a record is shown shared under, or that it is not.
fn show(tx: &Transaction<'_>, id: &Uuid, under: Option<&str>) -> anyhow::Result<()> {
    tx.execute(
        "UPDATE store.notes SET shown_under = ?1 WHERE id = ?2",
        params![under, id.to_string()],
    )?;
    Ok(())
}

/// Records that the traces of a record are owed a purge, from `at` unless already owed.
fn owe(tx: &Transaction<'_>, id: &Uuid, at: &str) -> anyhow::Result<()> {
    tx.execute(
        "UPDATE store.notes SET purge_owed_at = coalesce(purge_owed_at, ?1) WHERE id = ?2",
        params![at, id.to_string()],
    )?;
    Ok(())
}

fn history(
    tx: &Transaction<'_>,
    note: &str,
    at: &str,
    what: &str,
    old_path: Option<&str>,
    new_path: Option<&str>,
) -> anyhow::Result<()> {
    tx.execute(
        "INSERT INTO store.history(note, at, what, old_path, new_path, who)
         VALUES (?1, ?2, ?3, ?4, ?5, 'pass')",
        params![note, at, what, old_path, new_path],
    )?;
    Ok(())
}

/// The file's facts as its history keeps them: hash, size and time, never its text.
fn file_history(
    tx: &Transaction<'_>,
    note: &str,
    at: &str,
    what: &str,
    path: Option<&str>,
    n: &Note,
    (size, mtime_ns): (i64, i64),
) -> anyhow::Result<()> {
    tx.execute(
        "INSERT INTO store.history(note, at, what, new_path, file_hash, size, file_ns, who)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pass')",
        params![note, at, what, path, &n.hash[..], size, mtime_ns],
    )?;
    Ok(())
}

fn said(n: &Note) -> (Option<String>, Option<String>) {
    let dates: Vec<String> = n.dates.iter().map(ToString::to_string).collect();
    (
        (!dates.is_empty()).then(|| dates.join(" ")),
        (!n.said_from.is_empty()).then(|| n.said_from.join(" ")),
    )
}

/// A vault's row and its home source. Its id and who made it are what `mark` says; without one the
/// id is new, and brain made the folder when it holds brain's two.
pub(crate) fn new_vault(
    tx: &Transaction<'_>,
    store: &str,
    root: &Path,
    mark: Option<Mark>,
) -> anyhow::Result<String> {
    let layout = Layout::default();
    let Mark { id, made } = mark.unwrap_or_else(|| Mark {
        id: Uuid::now_v7(),
        made: root.join(&layout.inbox).is_dir() && root.join(&layout.memory).is_dir(),
    });
    let id = id.to_string();
    let root = root.to_string_lossy();
    tx.execute(
        &format!(
            "INSERT INTO {store}.vaults(id, path, save_folder, made) VALUES (?1, ?2, '0-inbox', ?3)"
        ),
        params![id, root, made],
    )?;
    tx.execute(
        &format!(
            "INSERT INTO {store}.sources(vault, kind, name, path) VALUES (?1, 'home', 'home', ?2)"
        ),
        params![id, root],
    )?;
    Ok(id)
}

/// C1: a new record.
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert(
    tx: &Transaction<'_>,
    source: i64,
    id: Uuid,
    path: &str,
    n: &Note,
    (size, mtime_ns, file): (i64, i64, Option<FileId>),
    today: Date,
    at: &str,
) -> anyhow::Result<()> {
    let (volume, file_id, birth_ns) = store::file_columns(file);
    let (said, said_from) = said(n);
    // A record is told only by a line: what a list or broken frontmatter is read as is not said.
    let [owner, confirmed, review, status] = lines_of(n)
        .unwrap_or_default()
        .map(|(v, line)| (line.as_ref().and(v), line));
    let id = id.to_string();
    tx.execute(
        "INSERT INTO store.notes(id, source, path, volume, file_id, birth_ns, size, mtime_ns,
                                 file_hash, words_hash, here, first_seen, said, said_from,
                                 owner, line_owner, confirmed, line_confirmed, review,
                                 line_review, status, line_status, status_at, filters)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22, ?23)",
        params![
            id,
            source,
            path,
            volume,
            file_id,
            birth_ns,
            size,
            mtime_ns,
            &n.hash[..],
            &words_hash(n)[..],
            today.to_string(),
            said,
            said_from,
            owner.0,
            owner.1,
            confirmed.0,
            confirmed.1,
            review.0,
            review.1,
            status.0.clone(),
            status.1,
            status.0.map(|_| today.to_string()),
            serde_json::json!(n.filters).to_string(),
        ],
    )?;
    if let Some(day) = &confirmed.0 {
        keep_words(tx, &id, n, day, today)?;
    }
    file_history(tx, &id, at, "new", Some(path), n, (size, mtime_ns))
}

/// C3 and C5 to C8: a claimed record takes what its file says now.
fn update(
    tx: &Transaction<'_>,
    rec: &Record,
    n: &Note,
    filters: &str,
    (size, mtime_ns, file): (i64, i64, Option<FileId>),
    today: Date,
    at: &str,
) -> anyhow::Result<()> {
    let id = rec.id.to_string();
    let (volume, file_id, birth_ns) = store::file_columns(file);
    let (said, said_from) = said(n);
    let words = words_hash(n);
    tx.execute(
        "UPDATE store.notes SET volume = ?1, file_id = ?2, birth_ns = ?3, size = ?4,
                mtime_ns = ?5, file_hash = ?6, words_hash = ?7, said = ?8,
                said_from = ?9, filters = ?10
         WHERE id = ?11",
        params![
            volume,
            file_id,
            birth_ns,
            size,
            mtime_ns,
            &n.hash[..],
            &words[..],
            said,
            said_from,
            filters,
            id
        ],
    )?;
    // The same bytes read into other words are another brain's reading, not a change.
    if rec.words_hash != words && rec.file_hash != n.hash {
        tx.execute(
            "UPDATE store.notes SET changed = ?1, changed_file_ns = ?2 WHERE id = ?3",
            params![today.to_string(), mtime_ns, id],
        )?;
        file_history(tx, &id, at, "changed", None, n, (size, mtime_ns))?;
    }
    // C6: an id the file holds that no record has, written by an older brain.
    if let Some(fid) = n.id {
        tx.execute(
            "INSERT INTO store.ids(id, note)
             SELECT ?1, ?2 WHERE NOT EXISTS (SELECT 1 FROM store.notes WHERE id = ?1)
                             AND NOT EXISTS (SELECT 1 FROM store.ids WHERE id = ?1)",
            params![fid.to_string(), id],
        )?;
    }
    let mut told = false;
    for (((value, line), (column, line_column)), held) in
        lines_of(n).into_iter().flatten().zip(LINES).zip(&rec.lines)
    {
        match line {
            // C7. A line written or changed sets what it says; one that does not parse sets none.
            Some(line) if Some(&line) != held.as_ref() => {
                tx.execute(
                    &format!(
                        "UPDATE store.notes SET {column} = ?1, {line_column} = ?2 WHERE id = ?3"
                    ),
                    params![value, line, id],
                )?;
                if column == "status" {
                    tx.execute(
                        "UPDATE store.notes SET status_at = ?1 WHERE id = ?2",
                        params![today.to_string(), id],
                    )?;
                }
                if let ("confirmed", Some(day)) = (column, &value) {
                    keep_words(tx, &id, n, day, today)?;
                }
                told = true;
            }
            // C8. A line taken away clears what it set, and nothing a command set since.
            None if held.is_some() => {
                tx.execute(
                    &format!(
                        "UPDATE store.notes
                         SET {column} = CASE WHEN {column} IS {line_column} THEN NULL
                                             ELSE {column} END,
                             {line_column} = NULL
                         WHERE id = ?1"
                    ),
                    [&id],
                )?;
            }
            _ => {}
        }
    }
    if told {
        history(tx, &id, at, "told", None, None)?;
    }
    Ok(())
}

/// The words a confirmation of `day` is of, as they are when it is read, kept only when no
/// confirmation was taken before or `day` is later than the one that was: a line that goes for a
/// pass, a note back from gone or an older version put back comes back to the words it confirmed,
/// never to the words there now. A day still to come, a typo or a clock run ahead, is taken as
/// `today`, and one already held, from a pass whose own clock ran ahead, holds nothing back.
/// A day between a restore's copy and the restore keeps no words: the store never saw what was
/// confirmed then, and the words there now may have been edited since.
fn keep_words(
    tx: &Transaction<'_>,
    id: &str,
    n: &Note,
    day: &str,
    today: Date,
) -> anyhow::Result<()> {
    let today = today.to_string();
    let day = day.min(today.as_str());
    let gap: Option<String> = tx
        .query_row(
            "SELECT value FROM store.meta WHERE key = ?1",
            [store::RESTORED_GAP],
            |r| r.get(0),
        )
        .optional()?;
    let unseen = gap
        .as_deref()
        .and_then(|gap| gap.split_once(' '))
        .is_some_and(|(copied, restored)| copied <= day && day <= restored);
    let later = tx.execute(
        "UPDATE store.notes
         SET confirmed_hash = CASE WHEN ?4 THEN NULL ELSE words_hash END,
             confirmed_for = CASE WHEN ?4 THEN NULL ELSE ?2 END
         WHERE id = ?1 AND (confirmed_for IS NULL OR confirmed_for < ?2 OR confirmed_for > ?3)",
        params![id, day, today, unseen],
    )?;
    if later == 0 {
        return Ok(());
    }
    if unseen {
        tx.execute("DELETE FROM store.confirmed_words WHERE note = ?1", [id])?;
    } else {
        tx.execute(
            "INSERT OR REPLACE INTO store.confirmed_words(note, title, body) VALUES (?1, ?2, ?3)",
            params![id, n.title, n.body],
        )?;
    }
    Ok(())
}

/// C9: the index row of the note, keyed by its record.
fn index_row(
    tx: &Transaction<'_>,
    (note, place, size, mtime_ns): (Uuid, Place, i64, i64),
    path: &str,
    n: &Note,
    filters: &str,
    model: Option<&str>,
) -> anyhow::Result<()> {
    let text = text_hash(n);
    let id: i64 = tx.query_row(
        "INSERT INTO main.notes(note, frontmatter_id, path, hash, size, mtime_ns, title, tags,
                                kind, place, disclosure, owner, review, said, corrects,
                                supersedes, text_hash, stem, filters, embedded)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?20,
                 ?21,
                 EXISTS (SELECT 1 FROM main.vectors
                         WHERE model = ?18 AND recipe = ?19 AND text_hash = ?17))
         ON CONFLICT(note) DO UPDATE SET
             frontmatter_id = excluded.frontmatter_id, path = excluded.path,
             hash = excluded.hash, size = excluded.size, mtime_ns = excluded.mtime_ns,
             title = excluded.title, tags = excluded.tags, kind = excluded.kind,
             place = excluded.place, disclosure = excluded.disclosure, owner = excluded.owner,
             review = excluded.review, said = excluded.said, corrects = excluded.corrects,
             supersedes = excluded.supersedes, text_hash = excluded.text_hash,
             stem = excluded.stem, filters = excluded.filters, embedded = excluded.embedded
         RETURNING id",
        params![
            note.to_string(),
            n.id.map(|u| u.to_string()),
            path,
            &n.hash[..],
            size,
            mtime_ns,
            n.title,
            serde_json::to_string(&n.tags)?,
            n.kind.as_str(),
            place.as_str(),
            n.disclosure.as_str(),
            n.owner,
            n.review.map(|d| d.to_string()),
            said(n).0,
            n.corrects,
            n.supersedes,
            &text[..],
            model,
            RECIPE,
            crate::recent::stem(path),
            filters,
        ],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO main.notes_content(id, title, tags, body) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title, tags = excluded.tags,
                                       body = excluded.body
         WHERE (title, tags, body) IS NOT (excluded.title, excluded.tags, excluded.body)",
        params![id, n.title, n.tags.join(" "), n.body],
    )?;
    tx.execute("DELETE FROM main.links WHERE source_id = ?1", [id])?;
    for target in &n.links {
        tx.execute(
            "INSERT OR IGNORE INTO main.links(source_id, target) VALUES (?1, ?2)",
            params![id, target],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_records_of_a_pass_are_read_without_a_sort() {
        let conn = crate::db::open_memory().unwrap();
        conn.execute_batch("ATTACH ':memory:' AS store").unwrap();
        for (_, sql) in store::MIGRATIONS.steps {
            let sql = sql.replace("CREATE TABLE ", "CREATE TABLE store.");
            let sql = sql.replace("CREATE UNIQUE INDEX ", "CREATE UNIQUE INDEX store.");
            let sql = sql.replace("CREATE INDEX ", "CREATE INDEX store.");
            conn.execute_batch(&sql).unwrap();
        }
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {RECORDS_SQL}"))
            .unwrap()
            .query_map([1], |r| r.get(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(plan, ["SCAN store.notes"]);
        let gone = store::gone_sql("store.notes");
        let walked: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {gone}"))
            .unwrap()
            .query_map([], |r| r.get(3))
            .unwrap()
            .map(Result::unwrap)
            .filter(|step: &String| step.contains("notes_here_path"))
            .collect();
        assert_eq!(walked, Vec::<String>::new());
        let owed: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {OWED_SQL}"))
            .unwrap()
            .query_map([1], |r| r.get(3))
            .unwrap()
            .map(Result::unwrap)
            .filter(|step: &String| step.contains("notes_here_path"))
            .collect();
        assert_eq!(owed, Vec::<String>::new());
    }
}
