//! A chat's rows become its day notes, `<save folder>/whatsapp/<chat>/<day>.md`. A note is made
//! from rows alone and never read back for a line. brain writes over a file only while it holds
//! what brain wrote, or said it was about to: anything else there, or nothing where brain left a
//! file, is the person's doing, and the day is stopped.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, ensure};
use brain_index::Index;
use brain_index::store::Store;
use brain_index::whatsapp::{
    DELETED, REMOVED, VIDEO_CALL, VOICE_CALL, WaLeft, WaNoted, WaPart, WaShown, WaTx, folder_mark,
    in_mark,
};
use brain_note::{Vault, rel_key};
use brain_platform::fs::{
    Privacy, archive, is_folder, remove_unchanged, replace_unchanged, write_atomic,
};
use jiff::civil::Date;
use jiff::tz::{Offset, TimeZone};
use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

/// A day's file splits before it reaches this.
const PART_BYTES: usize = 1024 * 1024;
/// The most of one message a note shows.
const TEXT_CHARS: usize = 65_536;
const NAME_CHARS: usize = 100;
const DIR_BYTES: usize = 80;
/// One chat is written no more often than this.
const PACE: SignedDuration = SignedDuration::from_secs(1);
/// The most days one turn writes, so the daemon's other work waits no longer.
const TURN: usize = 50;
/// The folder of the save folder that day notes are written in and that is kept out of git.
pub const FOLDER: &str = "whatsapp";
/// The file in a chat's folder that says brain made it, and for which chat. The walk of notes
/// passes over its dot, and the folder's ignore rule keeps it out of git.
const MARKER: &str = ".brain-chat";

/// The daemon's writing of day notes.
#[derive(Default)]
pub struct Renderer {
    /// When each chat was last written.
    last: HashMap<i64, Timestamp>,
    /// The days that failed or wait, each with the turn that last tried it.
    unsettled: HashMap<(i64, Date), u64>,
    turns: u64,
}

impl Renderer {
    /// Writes the days of `vault` whose rows changed. What cannot be written waits for a later
    /// turn, and holds up no other.
    pub fn turn(&mut self, store: &Store, vault: &Vault, now: Timestamp) -> anyhow::Result<()> {
        // A folder that is away has its files still: written now, each would count as deleted.
        if !is_folder(&vault.root) {
            return Ok(());
        }
        let Some(id) = store.vault_here(&vault.root)? else {
            return Ok(());
        };
        let mut due: Vec<(i64, Date)> = store
            .wa_stale(&id)?
            .into_iter()
            .filter(|(chat, _)| {
                self.last.get(chat).is_none_or(|at| {
                    !(SignedDuration::ZERO..PACE).contains(&now.duration_since(*at))
                })
            })
            .collect();
        // A day that failed or waits goes behind those not tried yet, the one tried longest ago
        // first, so that none keeps another from its turn.
        due.sort_by_key(|day| self.unsettled.get(day).copied());
        self.turns += 1;
        let save = store.save_folder(&id)?;
        let mut failed = Ok(());
        for (chat, date) in due.into_iter().take(TURN) {
            self.last.insert(chat, now);
            let written = day(store, vault, &save, chat, date, now);
            match written {
                Ok(true) => self.unsettled.remove(&(chat, date)),
                _ => self.unsettled.insert((chat, date), self.turns),
            };
            failed = failed.and(written.map(drop));
        }
        failed.map_err(unnamed)
    }
}

/// Records the chat folders of `vault` that stand marked and unrecorded: those of a lost store,
/// or of one older than their first note. So a chat is written where it was, and a hold of it
/// reaches what was written there.
pub fn recognise(store: &Store, vault: &Vault) -> anyhow::Result<()> {
    let Some(id) = store.vault_here(&vault.root)? else {
        return Ok(());
    };
    let chats = store.save_folder(&id)?.join(FOLDER);
    let entries = match fs::read_dir(vault.root.join(&chats)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let known: Vec<String> = store.wa_read(|tx| tx.dirs(&id))?;
    let known: Vec<String> = known.iter().map(|dir| fold(dir)).collect();
    let mut found = Vec::new();
    // A mark that cannot be read is said, and keeps no other folder from being recorded.
    let mut unread = Ok(());
    for entry in entries {
        let entry = entry?;
        let Ok(dir) = entry.file_name().into_string() else {
            continue;
        };
        if !known.contains(&fold(&dir)) {
            match marked(&entry.path(), &dir) {
                Ok(mark) => found.extend(mark.map(|mark| (dir, mark))),
                Err(error) => unread = Err(error),
            }
        }
    }
    // Most looks find nothing, and wait for no writer.
    if found.is_empty() {
        return Ok(unread?);
    }
    store.wa_write(|tx| {
        // Asked here, so a folder a hold queued meanwhile stays on its way out.
        let queued = tx.queued(&id)?;
        for (dir, mark) in &found {
            if !doomed(&queued, &rel_key(&chats.join(dir))) {
                tx.found_folder(&id, dir, mark)?;
            }
        }
        Ok(())
    })?;
    Ok(unread?)
}

/// What the file in the chat folder `dir` says: the chat's `mark`, which tells nothing without
/// the Names key, and that mark with the folder's name, so that a copy of the folder, or one
/// renamed, is not taken for brain's.
fn marker(mark: &[u8], dir: &str) -> String {
    let here = hash(&[mark, fold(dir).as_bytes()].concat());
    format!("{} {}", hex(mark), hex(&here))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The mark of the chat that the folder at `path`, named `dir`, says it is brain's folder of.
/// `None` when it has no such file, is no folder, or the file says something else.
fn marked(path: &Path, dir: &str) -> io::Result<Option<Vec<u8>>> {
    let said = match fs::read(path.join(MARKER)) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        said => said?,
    };
    let said = String::from_utf8_lossy(&said);
    let mark: Option<Vec<u8>> = (0..32)
        .map(|i| u8::from_str_radix(said.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    Ok(mark.filter(|mark| said == marker(mark, dir)))
}

/// Marks `folder`, which a file of the chat `jid_hash` is about to be written in.
fn mark(root: &Path, folder: &Path, jid_hash: &[u8]) -> anyhow::Result<()> {
    let dir = folder.file_name().and_then(|dir| dir.to_str());
    let dir = dir.context("a chat's folder has a name")?;
    let new = marker(&folder_mark(jid_hash), dir);
    write_atomic(root, &folder.join(MARKER), new.as_bytes(), Privacy::Normal)?;
    Ok(())
}

/// `error` for the daemon's log, which names no path and no chat.
pub fn unnamed(error: anyhow::Error) -> anyhow::Error {
    let why = match error.downcast_ref::<io::Error>() {
        Some(io) => io.kind().to_string(),
        None => error.to_string(),
    };
    anyhow!("brain could not write a chat's note: {why}")
}

/// Writes the note of the chat `chat` for `day` into `vault`, when brain may. What it
/// did before a failure stays recorded. `false` when the day is still to be written.
pub fn day(
    store: &Store,
    vault: &Vault,
    save: &Path,
    chat: i64,
    day: Date,
    now: Timestamp,
) -> anyhow::Result<bool> {
    // Each pass is one transaction from its first read to its record, so no hold passes it.
    let pass = || store.wa_write(|tx| Ok(write(tx, vault, save, chat, day, now)))?;
    // The first records what is about to be written, the second writes it. Rows that change
    // between the two have the second record anew, and a later turn writes.
    let mut done = pass()?;
    if done == Pass::Claimed {
        done = pass()?;
    }
    Ok(done == Pass::Settled)
}

/// How far a pass got with a day.
#[derive(PartialEq)]
enum Pass {
    /// Nothing more is owed.
    Settled,
    /// It is not to be written yet.
    Waits,
    /// What is about to be written is on record now, and no file was touched.
    Claimed,
}

/// Writes again a day brain had stopped writing, as the person asked: what stands where its files
/// go is moved to the archive first. A day with held words is then written without them.
pub fn resume(
    store: &Store,
    vault: &Vault,
    idx: &mut Index,
    chat: i64,
    day: Date,
    now: Timestamp,
) -> anyhow::Result<()> {
    let found = store.wa_read(|tx| {
        let Some(noted) = tx.noted(chat)? else {
            return Ok(None);
        };
        let queued = tx.queued(&noted.vault)?;
        Ok(Some((
            tx.day_parts(chat, day)?,
            tx.reviewed()?,
            tx.shown_lines(chat, day)?.is_empty(),
            queued,
            noted,
        )))
    })?;
    let Some((parts, reviewed, empty, queued, noted)) = found else {
        return Ok(());
    };
    let held = parts.iter().any(|p| p.held_words);
    // With nothing to write it from, the person's file stays where it is.
    if empty && !held {
        return store.wa_write(|tx| tx.drop_resume(chat, day));
    }
    // What a hold queued under the day's files is deleted first.
    if !reviewed || parts.iter().any(|p| doomed(&queued, &p.path)) {
        return Ok(());
    }
    let save = store.save_folder(&noted.vault)?;
    // What cannot be moved aside is the person's to put right: the request is dropped and status
    // says so, rather than tried at every look.
    if let Err(error) = move_aside(vault, &save, &parts) {
        store.wa_write(|tx| tx.refuse_resume(chat, day))?;
        return Err(error);
    }
    // So that the index has nothing of what was archived, and knows where a moved file went.
    idx.reindex(vault, now)?;
    store.wa_write(|tx| {
        // Asked here, so a hold that landed since keeps its moved copies out too.
        let held = tx.day_parts(chat, day)?.iter().any(|p| p.held_words);
        for part in &parts {
            if held {
                tx.keep_moved(&noted.vault, &part.path)?;
            }
            tx.unkeep(&noted.vault, &part.path)?;
        }
        tx.drop_day(chat, day)
    })?;
    self::day(store, vault, &save, chat, day, now).map(drop)
}

/// Moves what stands where the files of `parts` go into the archive.
fn move_aside(vault: &Vault, save: &Path, parts: &[WaPart]) -> anyhow::Result<()> {
    // Before anything of theirs moves: nothing is archived that could not be written again, or
    // that git would then take.
    keep_out_of_git(&vault.root, &save.join(FOLDER))?;
    for part in parts {
        let chats = Path::new(&part.path)
            .ancestors()
            .nth(2)
            .context("a day's note is in no chat's folder")?;
        keep_out_of_git(&vault.root, &vault.layout.archive.join(chats))?;
    }
    for part in parts {
        let rel = Path::new(&part.path);
        match fs::symlink_metadata(vault.root.join(rel)) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            found => {
                found?;
                archive(&vault.root, rel, &vault.layout.archive)?;
            }
        }
    }
    Ok(())
}

/// Whether `path` is one of `queued` or inside one, as a disk that ignores case has it.
fn doomed(queued: &[String], path: &str) -> bool {
    let path = fold(path);
    queued.iter().any(|queued| {
        path.strip_prefix(&fold(queued))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// One file of a day: what is to be there, and what brain last wrote there.
struct File<'a> {
    part: u32,
    rel: PathBuf,
    new: Option<&'a str>,
    wrote: Option<&'a WaPart>,
}

fn write(
    tx: &WaTx,
    vault: &Vault,
    save: &Path,
    chat: i64,
    day: Date,
    now: Timestamp,
) -> anyhow::Result<Pass> {
    let root = vault.root.as_path();
    let Some(noted) = tx.noted(chat)? else {
        return Ok(Pass::Settled);
    };
    let parts = tx.day_parts(chat, day)?;
    // These wait: for the review, an unhold, or the purge that settles a day with held words.
    if !tx.reviewed()? || tx.held(&noted.jid_hash)? || parts.iter().any(|p| p.held_words) {
        return Ok(Pass::Waits);
    }
    let settled = || tx.rendered(chat, day).map(|()| Pass::Settled);
    if parts.iter().any(|p| p.stopped) {
        return settled();
    }
    let lines = tx.shown_lines(chat, day)?;
    // Nothing is written empty: after a restore a day's file is there and its lines are not.
    if lines.is_empty() {
        return settled();
    }
    let chats = save.join(FOLDER);
    // One found by its mark since the store lost its record is the chat's again.
    let had = match noted.dir.clone() {
        Some(dir) => Some(dir),
        None => {
            tx.claim_folders(&noted.jid_hash)?;
            // Of this vault only: another's folder of the same name is not this one.
            tx.noted(chat)?.and_then(|noted| noted.dir)
        }
    };
    let dir = match had {
        Some(dir) => dir,
        None => {
            // Where a hold of the chat deletes its folder, whole.
            let archived = vault.layout.archive.join(&chats);
            let places = [root.join(&chats), root.join(archived)];
            let dir = new_folder(&noted, &tx.dirs(&noted.vault)?, &places)?;
            tx.record_folder(&noted.vault, &dir, &noted.jid_hash)?;
            dir
        }
    };
    let before = day.yesterday()?;
    let linked =
        !tx.day_parts(chat, before)?.is_empty() || !tx.shown_lines(chat, before)?.is_empty();
    let texts = notes(&noted, day, linked, &lines)?;
    let last = parts.iter().map(|p| p.part).max().unwrap_or(0);
    let files: Vec<File> = (1..=last.max(u32::try_from(texts.len())?))
        .filter_map(|part| {
            let new = texts.get(part as usize - 1).map(String::as_str);
            let wrote = parts.iter().find(|p| p.part == part);
            let rel = match wrote {
                Some(wrote) => PathBuf::from(&wrote.path),
                None => {
                    new?;
                    chats.join(&dir).join(match part {
                        1 => format!("{day}.md"),
                        n => format!("{day}-{n}.md"),
                    })
                }
            };
            Some(File {
                part,
                rel,
                new,
                wrote,
            })
        })
        .collect();
    // What a hold queued is deleted with what was written to it since.
    let queued = tx.queued(&noted.vault)?;
    if files.iter().any(|f| doomed(&queued, &rel_key(&f.rel))) {
        return Ok(Pass::Waits);
    }
    // All are looked at before any is written.
    let mut there = Vec::new();
    let mut theirs = false;
    for file in &files {
        match standing(root, file)? {
            Some(bytes) => there.push(bytes),
            None => {
                theirs = true;
                if file.wrote.is_none() {
                    tx.wrote_part(chat, day, file.part, &rel_key(&file.rel), &[], now)?;
                }
            }
        }
    }
    if theirs {
        tx.stop_day(chat, day)?;
        return settled();
    }
    keep_out_of_git(root, &chats)?;
    // What is to be left at each path is on record before any file is touched.
    let mut claimed = false;
    for (file, there) in files.iter().zip(&there) {
        let left = WaLeft {
            wrote: there.as_deref().map_or_else(Vec::new, hash),
            claim: Some(file.new.map_or_else(Vec::new, |new| hash(new.as_bytes()))),
        };
        if file.wrote.is_none_or(|w| w.left.claim != left.claim) {
            tx.claim_part(chat, day, file.part, &rel_key(&file.rel), &left, now)?;
            claimed = true;
        }
    }
    if claimed {
        return Ok(Pass::Claimed);
    }
    for (file, there) in files.iter().zip(there) {
        match file.new {
            Some(text) => {
                let bytes = text.as_bytes();
                // Before the file, so none of brain's stands in a folder with no mark.
                let folder = file.rel.parent().context("a day's note is in a folder")?;
                mark(root, folder, &noted.jid_hash)?;
                if there.as_deref() != Some(bytes) {
                    replace_unchanged(
                        root,
                        &file.rel,
                        |on_disk| on_disk == there.as_deref(),
                        bytes,
                        Privacy::Normal,
                    )?;
                }
                tx.wrote_part(chat, day, file.part, &rel_key(&file.rel), &hash(bytes), now)?;
            }
            None => {
                remove_unchanged(root, &file.rel, |on_disk| on_disk == there.as_deref())?;
                tx.drop_part(chat, day, file.part)?;
            }
        }
    }
    settled()
}

fn hash(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// What brain may write over where `file` goes: the bytes there, or none, when that is nothing
/// yet or brain's own. `None` when it is the person's.
fn standing(root: &Path, file: &File) -> io::Result<Option<Option<Vec<u8>>>> {
    let path = root.join(&file.rel);
    let found = match fs::symlink_metadata(&path) {
        // A file brain wrote that is gone was deleted or moved.
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let ours = file.wrote.is_none_or(|wrote| wrote.left.may_be_gone());
            return Ok(ours.then_some(None));
        }
        found => found?,
    };
    if !found.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path)?;
    // What it would write is there already, or what it wrote or said it would.
    let ours = file.new.is_some_and(|new| new.as_bytes() == bytes)
        || file.wrote.is_some_and(|wrote| wrote.left.is(&hash(&bytes)));
    Ok(ours.then_some(Some(bytes)))
}

/// Makes the ignore file of `folder`, which holds chats' notes, end with the rule that keeps all
/// of the folder out of git, the file itself included. A later rule wins, in it and over one
/// above.
fn keep_out_of_git(root: &Path, folder: &Path) -> anyhow::Result<()> {
    let failed = "no chat note is written or moved: a whatsapp/.gitignore could not be made to \
                  keep them out of git";
    let rel = &folder.join(".gitignore");
    let path = root.join(rel);
    let kept = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        found => {
            // git reads no link here.
            ensure!(found.context(failed)?.is_file(), failed);
            Some(fs::read(&path).context(failed)?)
        }
    };
    let mut rules = kept.clone().unwrap_or_default();
    if rules.trim_ascii_end().rsplit(|b| *b == b'\n').next() == Some(b"*") {
        return Ok(());
    }
    if !rules.is_empty() && !rules.ends_with(b"\n") {
        rules.push(b'\n');
    }
    rules.extend_from_slice(b"*\n");
    replace_unchanged(
        root,
        rel,
        |on_disk| on_disk == kept.as_deref(),
        &rules,
        Privacy::Normal,
    )
    .context(failed)
}

/// A folder name for a chat that no other chat of its vault has, however a disk compares names,
/// and under which nothing stands in `places`: what is there already is not brain's.
fn new_folder(noted: &WaNoted, taken: &[String], places: &[PathBuf]) -> io::Result<String> {
    let taken: Vec<String> = taken.iter().map(|dir| fold(dir)).collect();
    let base = plain_name(&noted.name);
    let short: String = noted
        .jid_hash
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut dir = base.clone();
    let mut n = 1;
    while taken.contains(&fold(&dir)) || stands(places, &dir)? {
        dir = match n {
            1 => format!("{base}-{short}"),
            n => format!("{base}-{short}-{n}"),
        };
        n += 1;
    }
    Ok(dir)
}

/// Whether anything is called `name` in one of `places`, as the disk itself compares names.
fn stands(places: &[PathBuf], name: &str) -> io::Result<bool> {
    for place in places {
        match fs::symlink_metadata(place.join(name)) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            found => return found.map(|_| true),
        }
    }
    Ok(false)
}

/// `name` as a file system that ignores case, and how accents are composed, compares it.
fn fold(name: &str) -> String {
    name.nfd()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// `name` as one folder name every system takes and the walk of notes reads.
fn plain_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c })
        .collect();
    // The walk passes over names that start with a dot or an underscore.
    let safe = safe.trim_start_matches([' ', '.', '_']);
    let mut end = safe.len().min(DIR_BYTES);
    while !safe.is_char_boundary(end) {
        end -= 1;
    }
    // Windows drops a dot or a space at the end.
    let safe = safe[..end].trim_end_matches([' ', '.']);
    // Windows keeps these for devices, with whatever extension.
    let stem = safe.split('.').next().unwrap_or_default();
    let stem = stem.trim_end().to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || port
            .is_some_and(|n| n.chars().count() == 1 && "0123456789\u{b9}\u{b2}\u{b3}".contains(n));
    match safe {
        "" => "chat".to_string(),
        _ if device => format!("chat-{safe}"),
        _ => safe.to_string(),
    }
}

/// A line break in any spelling a reader may take as one.
fn breaks(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// Another's words as part of one line, with nothing in them a terminal would act on.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if breaks(c) || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}

fn name(name: &str) -> String {
    one_line(name).chars().take(NAME_CHARS).collect()
}

/// Another's words as markdown shows them and does nothing with: no picture or embed fetched
/// when the note is read, no HTML, and no comment hiding what follows.
fn inert(text: &str) -> String {
    let mut inert = String::with_capacity(text.len());
    let mut last = None;
    for c in text.chars() {
        if matches!(c, '\\' | '[' | '<') || (c == '%' && last == Some('%')) {
            inert.push('\\');
        }
        inert.push(c);
        last = Some(c);
    }
    inert
}

/// A line of a note, its quote above it. Further lines of a message are indented, so none of
/// them starts a heading, a fence or a line of its own.
fn entry(line: &WaShown) -> anyhow::Result<String> {
    let zone = TimeZone::fixed(Offset::from_seconds(line.utc_offset)?);
    let time = Timestamp::from_second(line.at)?.to_zoned(zone);
    let text: String = line.text.chars().take(TEXT_CHARS).collect();
    let mut rows = text
        .split(breaks)
        .map(|row| inert(&one_line(row)))
        .filter(|row| !row.trim().is_empty());
    // Quoted in quotes, so it starts nothing either. The blank line ends the quote: a reply right
    // under it is drawn as part of it.
    let mut entry = match &line.quote {
        Some(quote) => format!("> \"{}\"\n\n", inert(&one_line(quote))),
        None => String::new(),
    };
    let time = time.strftime("%H:%M");
    let who = inert(&name(&line.sender_name));
    let first = rows.next();
    entry.push_str(&match line.kind.as_str() {
        // A call is no one's words, so the name is inside it, as a name in a mark. The bracket
        // is escaped as a reference's is.
        call @ (VOICE_CALL | VIDEO_CALL) => {
            let lasted = first.map(|lasted| format!(", {lasted}"));
            let who = inert(&in_mark(&name(&line.sender_name)));
            format!(
                "{time} \\[{call}, from {who}{}]",
                lasted.unwrap_or_default()
            )
        }
        _ => format!("{time} {who}: {}", first.unwrap_or_default()),
    });
    for row in rows {
        entry.push_str(&format!("\n    {row}"));
    }
    if text.len() < line.text.len() {
        entry.push_str(" [cut]");
    }
    let mark = match line.kind.as_str() {
        DELETED => Some("[deleted by sender]"),
        REMOVED => Some("[deleted]"),
        _ => line.edited.then_some("(edited)"),
    };
    if let Some(mark) = mark {
        // A deleted line has no words, so its name's space is the one before the mark.
        if !entry.ends_with(' ') {
            entry.push(' ');
        }
        entry.push_str(mark);
    }
    entry.push('\n');
    Ok(entry)
}

/// The note of a day, in as many files as keep each under `PART_BYTES`.
fn notes(
    noted: &WaNoted,
    day: Date,
    linked: bool,
    lines: &[WaShown],
) -> anyhow::Result<Vec<String>> {
    // A JSON string is a YAML one.
    let quoted = |text: &str| serde_json::Value::from(text).to_string();
    let chat = name(&noted.name);
    let mut spoke: Vec<String> = Vec::new();
    for line in lines {
        let who = name(&line.sender_name);
        if !spoke.contains(&who) {
            spoke.push(who);
        }
    }
    let spoke: String = spoke
        .iter()
        .map(|who| format!("  - {}\n", quoted(who)))
        .collect();
    let front = format!(
        "---\nsource: whatsapp\nchat: {}\ngroup: {}\nparticipants:\n{spoke}date: {day}\n\
         visibility: private\n---\n",
        quoted(&chat),
        noted.group
    );
    let yesterday = match linked {
        true => format!("[Yesterday]({}.md)\n\n", day.yesterday()?),
        false => String::new(),
    };
    let head = |part: usize| {
        let of = match part {
            1 => String::new(),
            n => format!(" (part {n})"),
        };
        format!("{front}# {}, {day}{of}\n\n{yesterday}", inert(&chat))
    };
    let mut notes = Vec::new();
    let mut note = head(1);
    // The first line goes into the first part, however long its header.
    let bare = note.len();
    for line in lines {
        let entry = entry(line)?;
        if note.len() > bare && note.len() + entry.len() >= PART_BYTES {
            let next = head(notes.len() + 2);
            notes.push(std::mem::replace(&mut note, next));
        }
        note.push_str(&entry);
    }
    notes.push(note);
    Ok(notes)
}

#[cfg(test)]
mod tests;
