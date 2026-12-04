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
use brain_index::whatsapp::{WaLeft, WaNoted, WaPart, WaShown, WaTx};
use brain_note::{Split, Value, Vault, rel_key};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, archive, is_folder, remove_unchanged, replace_unchanged};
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
/// The frontmatter's `source` of a day note.
const SOURCE: &str = "whatsapp";

/// Whether `raw` is a day note: what others said, with nothing in it to keep or skip.
pub fn is_chat_note(raw: &str) -> bool {
    let split = Split::parse(raw);
    let fm = split.fm.as_ref().ok().and_then(Option::as_ref);
    fm.and_then(|fm| fm.get("source")) == Some(Value::Text(SOURCE.into()))
}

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
    pub fn turn(&mut self, dirs: &Dirs, vault: &Vault, now: Timestamp) -> anyhow::Result<()> {
        let store = Store::open(&dirs.data)?;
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
            let written = day(&store, &vault.root, &save, chat, date, now);
            match written {
                Ok(true) => self.unsettled.remove(&(chat, date)),
                _ => self.unsettled.insert((chat, date), self.turns),
            };
            failed = failed.and(written.map(drop));
        }
        failed.map_err(unnamed)
    }
}

/// `error` for the daemon's log, which names no path and no chat.
pub fn unnamed(error: anyhow::Error) -> anyhow::Error {
    let why = match error.downcast_ref::<io::Error>() {
        Some(io) => io.kind().to_string(),
        None => error.to_string(),
    };
    anyhow!("brain could not write a chat's note and tries again: {why}")
}

/// Writes the note of the chat `chat` for `day` into the vault at `root`, when brain may. What it
/// did before a failure stays recorded. `false` when the day is still to be written.
pub fn day(
    store: &Store,
    root: &Path,
    save: &Path,
    chat: i64,
    day: Date,
    now: Timestamp,
) -> anyhow::Result<bool> {
    // Each pass is one transaction from its first read to its record, so no hold passes it.
    let pass = || store.wa_write(|tx| Ok(write(tx, root, save, chat, day, now)))?;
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
    self::day(store, &vault.root, &save, chat, day, now).map(drop)
}

/// Moves what stands where the files of `parts` go into the archive.
fn move_aside(vault: &Vault, save: &Path, parts: &[WaPart]) -> anyhow::Result<()> {
    // Before anything of theirs moves: nothing is archived that could not be written again, or
    // that git would then take.
    keep_out_of_git(&vault.root, &save.join("whatsapp"))?;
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
    root: &Path,
    save: &Path,
    chat: i64,
    day: Date,
    now: Timestamp,
) -> anyhow::Result<Pass> {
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
    let dir = match &noted.dir {
        Some(dir) => dir.clone(),
        None => {
            let dir = new_folder(&noted, &tx.dirs(&noted.vault)?);
            tx.set_dir(chat, &dir)?;
            dir
        }
    };
    let chats = save.join("whatsapp");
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
        let new = file.new.map(str::as_bytes);
        let left = WaLeft {
            wrote: there.as_deref().map_or_else(Vec::new, hash),
            claim: Some(new.map_or_else(Vec::new, hash)),
        };
        if there.as_deref() != new && file.wrote.is_none_or(|w| w.left.claim != left.claim) {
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

/// A folder name for a chat that no other chat of its vault has, however a disk compares names.
fn new_folder(noted: &WaNoted, taken: &[String]) -> String {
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
    while taken.contains(&fold(&dir)) {
        dir = match n {
            1 => format!("{base}-{short}"),
            n => format!("{base}-{short}-{n}"),
        };
        n += 1;
    }
    dir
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
    entry.push_str(&format!(
        "{} {}: {}",
        time.strftime("%H:%M"),
        inert(&name(&line.sender_name)),
        rows.next().unwrap_or_default()
    ));
    for row in rows {
        entry.push_str(&format!("\n    {row}"));
    }
    if text.len() < line.text.len() {
        entry.push_str(" [cut]");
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
        "---\nsource: {SOURCE}\nchat: {}\ngroup: {}\nparticipants:\n{spoke}date: {day}\n\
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
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;

    use brain_index::whatsapp::{Delete, HeldBy, WaLine, WaQuote};
    use brain_note::{Split, Value};
    use brain_platform::fs::{Privacy, create_dir_private, remove, rename_within, write_atomic};
    use jiff::tz::{Offset, TimeZone};
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::whatsapp::tests::{Home, home};

    const DAY: &str = "2026-12-04";
    const ANA: &str = "0-inbox/whatsapp/Ana/2026-12-04.md";

    /// A linked, reviewed account whose notes are saved in the inbox.
    fn chats() -> Home {
        let h = home();
        h.linked(&h.vault_id());
        h.run("UPDATE wa_account SET reviewed = 1; UPDATE vaults SET save_folder = '0-inbox'");
        h
    }

    /// The address of whoever `n` stands for.
    fn address(n: u8) -> [u8; 32] {
        [n; 32]
    }

    fn chat(h: &Home, n: u8, name: &str) -> i64 {
        h.store()
            .wa_write(|tx| tx.chat(&address(n), name, false))
            .unwrap()
    }

    /// A line heard two hours east of UTC at `at`.
    struct Said<'a> {
        chat: i64,
        sender: u8,
        at: &'a str,
        name: &'a str,
        text: &'a str,
        /// What it replies to, and whose that was.
        quote: Option<(&'a str, u8)>,
    }

    fn said<'a>(chat: i64, at: &'a str, name: &'a str, text: &'a str) -> Said<'a> {
        Said {
            chat,
            sender: 1,
            at,
            name,
            text,
            quote: None,
        }
    }

    fn keep(h: &Home, said: &Said) {
        let at: Timestamp = said.at.parse().unwrap();
        let zone = TimeZone::fixed(Offset::constant(2));
        let sender = address(said.sender);
        let author = said.quote.map(|(_, n)| address(n));
        let id = format!("{}{}", said.at, said.sender);
        h.store()
            .wa_write(|tx| {
                tx.line(&WaLine {
                    chat: said.chat,
                    sender: &sender,
                    msg_id: &id,
                    at,
                    day: at.to_zoned(zone.clone()).date(),
                    utc_offset: 7200,
                    sender_name: said.name,
                    kind: "text",
                    text: Some(said.text),
                    quote: said
                        .quote
                        .zip(author.as_ref())
                        .map(|((text, _), author)| WaQuote {
                            text,
                            chat: author,
                            author,
                        }),
                    media_ref: None,
                })
                .map(drop)
            })
            .unwrap();
    }

    /// A line of Ana's own chat on the day, at `time` in UTC.
    fn line(h: &Home, chat: i64, time: &str, text: &str) {
        keep(h, &said(chat, &format!("{DAY}T{time}:00Z"), "Ana", text));
    }

    fn write_on(h: &Home, chat: i64, day: &str) -> anyhow::Result<()> {
        let store = h.store();
        let save = store.save_folder(&h.vault_id()).unwrap();
        super::day(
            &store,
            &h.vault.root,
            &save,
            chat,
            day.parse().unwrap(),
            Timestamp::UNIX_EPOCH,
        )
        .map(drop)
    }

    fn write(h: &Home, chat: i64) {
        write_on(h, chat, DAY).unwrap();
    }

    fn read(h: &Home, rel: &str) -> String {
        fs::read_to_string(h.vault.root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    fn there(h: &Home, rel: &str) -> bool {
        h.vault.root.join(rel).exists()
    }

    fn texts(h: &Home, sql: &str) -> Vec<String> {
        let conn = h.sql();
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Each part of each day brain wrote, with where it stands.
    fn parts(h: &Home) -> Vec<String> {
        texts(
            h,
            "SELECT day || ' ' || part || ' ' || note_path || iif(stopped, ' stopped', '')
             FROM wa_days ORDER BY chat, day, part",
        )
    }

    fn waiting(h: &Home) -> Vec<(i64, Date)> {
        h.store().wa_stale(&h.vault_id()).unwrap()
    }

    #[test]
    fn a_day_is_one_note_per_chat_in_the_macs_zone() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let club = chat(&h, 2, "Book club");
        // Half past eleven at night in UTC is the fourth, two hours east.
        keep(&h, &said(ana, "2026-12-03T23:30:00Z", "Ana", "late"));
        keep(&h, &said(ana, "2026-12-04T07:12:00Z", "Ana", "hello"));
        keep(
            &h,
            &Said {
                quote: Some(("quoted words", 1)),
                sender: 9,
                ..said(ana, "2026-12-04T07:13:00Z", "Me", "reply\nsecond line")
            },
        );
        // Another day and another chat are other notes.
        keep(&h, &said(ana, "2026-12-05T07:00:00Z", "Ana", "tomorrow"));
        keep(&h, &said(club, "2026-12-04T07:00:00Z", "Bo", "chapter"));

        write(&h, ana);

        assert_eq!(
            read(&h, ANA),
            "---\n\
             source: whatsapp\n\
             chat: \"Ana\"\n\
             group: false\n\
             participants:\n\
             \x20 - \"Ana\"\n\
             \x20 - \"Me\"\n\
             date: 2026-12-04\n\
             visibility: private\n\
             ---\n\
             # Ana, 2026-12-04\n\
             \n\
             01:30 Ana: late\n\
             09:12 Ana: hello\n\
             > \"quoted words\"\n\
             \n\
             09:13 Me: reply\n\
             \x20   second line\n"
        );
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
        assert!(!there(&h, "0-inbox/whatsapp/Ana/2026-12-05.md"));
        assert!(!there(&h, "0-inbox/whatsapp/Book club"));
        let hash = texts(&h, "SELECT lower(hex(wrote_hash)) FROM wa_days");
        let written: String = Sha256::digest(read(&h, ANA))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, [written]);

        // The next day links this one, a day brain has no line of is not linked, and a group says
        // that it is one.
        write_on(&h, ana, "2026-12-05").unwrap();
        let next = read(&h, "0-inbox/whatsapp/Ana/2026-12-05.md");
        assert!(
            next.contains(
                "# Ana, 2026-12-05\n\n[Yesterday](2026-12-04.md)\n\n09:00 Ana: tomorrow\n"
            ),
            "{next}"
        );
        h.run(&format!(
            "UPDATE wa_chats SET is_group = 1 WHERE id = {club}"
        ));
        write(&h, club);
        let theirs = read(&h, "0-inbox/whatsapp/Book club/2026-12-04.md");
        assert!(theirs.contains("group: true\n"), "{theirs}");
        assert!(!theirs.contains("Yesterday"), "{theirs}");
    }

    #[test]
    fn no_words_of_another_break_the_shape() {
        let h = chats();
        let ana = chat(&h, 1, "Ana\n---\nowner: mallory\u{2028}# top \"q\"");
        keep(
            &h,
            &Said {
                quote: Some(("# not\r\na heading", 1)),
                ..said(
                    ana,
                    "2026-12-04T07:00:00Z",
                    "Bo\n# name\u{7}",
                    "# one\n\n---\r\nkind: rule\u{2029}```\u{85}two\ttabbed\u{1b}[2J\u{b}three\u{c}four",
                )
            },
        );

        write(&h, ana);

        let dir = texts(&h, "SELECT dir FROM wa_chats").remove(0);
        let note = read(&h, &format!("0-inbox/whatsapp/{dir}/{DAY}.md"));
        let split = Split::parse(&note);
        let fm = split.fm.unwrap().unwrap();
        assert_eq!(fm.get("owner"), None);
        assert_eq!(fm.get("visibility"), Some(Value::Text("private".into())));
        assert_eq!(
            note,
            "---\n\
             source: whatsapp\n\
             chat: \"Ana --- owner: mallory # top \\\"q\\\"\"\n\
             group: false\n\
             participants:\n\
             \x20 - \"Bo # name\"\n\
             date: 2026-12-04\n\
             visibility: private\n\
             ---\n\
             # Ana --- owner: mallory # top \"q\", 2026-12-04\n\
             \n\
             > \"# not  a heading\"\n\
             \n\
             09:00 Bo # name: # one\n\
             \x20   ---\n\
             \x20   kind: rule\n\
             \x20   ```\n\
             \x20   two tabbed\\[2J\n\
             \x20   three\n\
             \x20   four\n"
        );
    }

    /// Another's words reach a note as words: nothing in them fetches a picture when the note is
    /// read, embeds a note, is HTML or hides what follows, and a reply is not part of its quote.
    #[test]
    fn nothing_in_anothers_words_is_live_markdown() {
        let h = chats();
        let ana = chat(&h, 1, "![c](http://example.com/c) %%");
        keep(
            &h,
            &Said {
                quote: Some(("![q](http://example.com/q) <i>", 1)),
                ..said(
                    ana,
                    "2026-12-04T07:00:00Z",
                    "<img src=x>",
                    "![a](http://example.com/a) ![[Other]] \\<b> 50% %%%\n%% hidden",
                )
            },
        );

        write(&h, ana);

        let dir = texts(&h, "SELECT dir FROM wa_chats").remove(0);
        let note = read(&h, &format!("0-inbox/whatsapp/{dir}/{DAY}.md"));
        let (front, body) = note.split_once("---\n# ").unwrap();
        assert!(
            front.contains("chat: \"![c](http://example.com/c) %%\"\n"),
            "{front}"
        );
        assert_eq!(
            body,
            "!\\[c](http://example.com/c) %\\%, 2026-12-04\n\
             \n\
             > \"!\\[q](http://example.com/q) \\<i>\"\n\
             \n\
             09:00 \\<img src=x>: !\\[a](http://example.com/a) !\\[\\[Other]] \\\\\\<b> 50% %\\%\\%\n\
             \x20   %\\% hidden\n"
        );
    }

    #[test]
    fn a_long_message_is_cut_and_a_long_name_capped() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let (name, text) = ("n".repeat(101), "t".repeat(65_537));
        keep(&h, &said(ana, "2026-12-04T07:00:00Z", &name, &text));

        write(&h, ana);

        let note = read(&h, ANA);
        let line = format!("09:00 {}: {} [cut]\n", "n".repeat(100), "t".repeat(65_536));
        assert!(note.ends_with(&line), "{}", note.len());
    }

    /// A turn writes newest first, so yesterday's note may be still to come; a restored day keeps
    /// its note and not its lines.
    #[test]
    fn yesterday_is_linked_before_it_is_written_and_after_its_lines_are_gone() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let linked = "[Yesterday](2026-12-03.md)";
        keep(&h, &said(ana, "2026-12-03T07:00:00Z", "Ana", "one"));
        line(&h, ana, "07:00", "two");
        write(&h, ana);
        assert!(read(&h, ANA).contains(linked), "to come");

        write_on(&h, ana, "2026-12-03").unwrap();
        h.run("DELETE FROM wa_lines WHERE day = '2026-12-03'");
        line(&h, ana, "07:01", "three");
        write(&h, ana);
        let note = read(&h, ANA);
        assert!(
            note.contains(linked) && note.contains("three"),
            "written: {note}"
        );
    }

    /// A history sync brings lines in any order, and not every message has words.
    #[test]
    fn lines_are_shown_in_the_order_said_and_only_with_words() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:05", "second");
        line(&h, ana, "07:00", "first");
        h.run(
            "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
                 SELECT chat, sender, 'photo', at, day, 'image' FROM wa_lines LIMIT 1",
        );

        write(&h, ana);

        let note = read(&h, ANA);
        assert!(
            note.ends_with("\n\n09:00 Ana: first\n09:05 Ana: second\n"),
            "{note}"
        );
    }

    #[test]
    fn a_day_splits_before_a_mebibyte() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let long = "x".repeat(60_000);
        for minute in 10..50 {
            line(&h, ana, &format!("07:{minute}"), &long);
        }

        write(&h, ana);

        // 17 lines of 60 012 bytes are under a mebibyte, and 18 are not.
        let files = [
            ANA.to_string(),
            "0-inbox/whatsapp/Ana/2026-12-04-2.md".to_string(),
            "0-inbox/whatsapp/Ana/2026-12-04-3.md".to_string(),
        ];
        for (file, lines) in files.iter().zip([17, 17, 6]) {
            let note = read(&h, file);
            assert!(note.len() < 1024 * 1024, "{file} {}", note.len());
            assert_eq!(note.matches(" Ana: x").count(), lines, "{file}");
            assert!(note.starts_with("---\nsource: whatsapp\n"), "{file}");
        }
        assert!(read(&h, &files[1]).contains("# Ana, 2026-12-04 (part 2)\n"));
        assert_eq!(
            parts(&h),
            [1, 2, 3].map(|n| format!("{DAY} {n} {}", files[n - 1]))
        );

        // Fewer lines need fewer files: brain's own that are left over go.
        h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");
        write(&h, ana);
        assert!(!there(&h, &files[1]) && !there(&h, &files[2]));
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    }

    /// A sender who changed their name with every message can make a header that leaves no room.
    #[test]
    fn no_part_of_a_day_is_a_header_alone() {
        let said = |sender_name: String, text: String| WaShown {
            sender_name,
            at: 0,
            utc_offset: 0,
            text,
            quote: None,
        };
        let long = "\u{1d6fc}".repeat(TEXT_CHARS);
        let mut lines = vec![said("Ana".to_string(), long)];
        lines.extend(
            (0..2_100).map(|n| said(format!("{n:0>4}{}", "\u{1d6fc}".repeat(96)), "x".into())),
        );
        let noted = WaNoted {
            vault: String::new(),
            jid_hash: Vec::new(),
            name: "Ana".to_string(),
            group: true,
            dir: None,
        };

        let parts = notes(&noted, DAY.parse().unwrap(), false, &lines).unwrap();

        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.contains("\n00:00 ")));
    }

    /// A part left over that the person changed, or took away, is theirs like any other.
    #[test]
    fn a_part_left_over_that_is_not_brains_stops_the_day() {
        for gone in [false, true] {
            let h = chats();
            let ana = chat(&h, 1, "Ana");
            let long = "x".repeat(60_000);
            for minute in 10..30 {
                line(&h, ana, &format!("07:{minute}"), &long);
            }
            write(&h, ana);
            let (first, second) = (ANA, "0-inbox/whatsapp/Ana/2026-12-04-2.md");
            match gone {
                true => remove(&h.vault.root.join(second)).unwrap(),
                false => h.put(second),
            }
            let before = read(&h, first);
            h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");

            write(&h, ana);

            assert_eq!(read(&h, first), before, "gone: {gone}");
            assert_eq!(there(&h, second), !gone, "gone: {gone}");
            assert_eq!(
                parts(&h),
                [
                    format!("{DAY} 1 {first} stopped"),
                    format!("{DAY} 2 {second} stopped")
                ],
                "gone: {gone}"
            );
        }
    }

    #[test]
    fn a_new_line_rewrites_brains_own_note() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        assert!(waiting(&h).is_empty());
        // As if brain had said it was deleting the file and never did.
        h.run("UPDATE wa_days SET removing = 1");

        line(&h, ana, "07:01", "two");
        assert_eq!(waiting(&h).len(), 1);
        write(&h, ana);

        assert!(read(&h, ANA).ends_with("09:00 Ana: one\n09:01 Ana: two\n"));
        assert!(waiting(&h).is_empty());
        assert_eq!(
            texts(&h, "SELECT removing || (claim_hash IS NULL) FROM wa_days"),
            ["01"]
        );
        // The same rows leave the file as it is, its time with it.
        let stamp = || {
            fs::metadata(h.vault.root.join(ANA))
                .unwrap()
                .modified()
                .unwrap()
        };
        let before = stamp();
        std::thread::sleep(Duration::from_millis(50));
        write(&h, ana);
        assert_eq!(stamp(), before);
    }

    /// What a person did with a note stays done: no write, and no new file in its place.
    #[test]
    fn a_hand_edited_moved_or_deleted_day_is_never_rewritten_or_recreated() {
        for what in ["edited", "moved", "archived", "deleted", "a folder"] {
            let h = chats();
            let ana = chat(&h, 1, "Ana");
            line(&h, ana, "07:00", "one");
            write(&h, ana);
            let hash = || texts(&h, "SELECT lower(hex(wrote_hash)) FROM wa_days");
            let wrote = hash();
            let root = &h.vault.root;
            let away = match what {
                "moved" => Some("kept.md"),
                "archived" => Some("_archive/0-inbox/whatsapp/Ana/2026-12-04.md"),
                _ => None,
            };
            match (what, away) {
                (_, Some(to)) => rename_within(root, Path::new(ANA), Path::new(to)).unwrap(),
                ("edited", _) => h.put(ANA),
                ("deleted", _) => remove(&root.join(ANA)).unwrap(),
                _ => {
                    remove(&root.join(ANA)).unwrap();
                    create_dir_private(&root.join(ANA)).unwrap();
                }
            }
            line(&h, ana, "07:01", "two");

            write(&h, ana);

            match what {
                "edited" => assert_eq!(read(&h, ANA), "words"),
                "a folder" => assert!(root.join(ANA).is_dir()),
                _ => assert!(!there(&h, ANA), "{what}"),
            }
            assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")], "{what}");
            assert!(waiting(&h).is_empty(), "{what}");
            assert_eq!(hash(), wrote, "{what}");
            // Stopped for good, whatever stands there later: nothing, or brain's own note again.
            if let Some(from) = away {
                rename_within(root, Path::new(from), Path::new(ANA)).unwrap();
            }
            if what == "deleted" || away.is_some() {
                let before = fs::read(root.join(ANA)).ok();
                line(&h, ana, "07:02", "three");
                write(&h, ana);
                assert_eq!(fs::read(root.join(ANA)).ok(), before, "{what}");
                assert!(waiting(&h).is_empty(), "{what}");
            }
        }
    }

    /// A file at a day's path that brain did not write is the person's, link or not.
    #[test]
    fn a_file_brain_did_not_write_is_left_and_the_day_stopped() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        h.put(ANA);

        write(&h, ana);

        assert_eq!(read(&h, ANA), "words");
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
        assert!(!there(&h, "0-inbox/whatsapp/.gitignore"));
    }

    /// A write that was cut after the file and before its record, and a restored store, find
    /// the file they would write: that one is brain's.
    #[test]
    fn a_note_that_already_says_what_the_rows_say_is_brains() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        h.run("UPDATE wa_days SET wrote_hash = X''");

        write(&h, ana);

        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
        assert_eq!(
            texts(&h, "SELECT '' || length(wrote_hash) FROM wa_days"),
            ["32"]
        );
    }

    /// A file is written over only while it holds what was looked at. Two parts recorded at one
    /// path stand in for a person writing between the look and the write.
    #[test]
    fn a_file_that_changed_since_it_was_looked_at_is_not_written_over() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let long = "x".repeat(60_000);
        for minute in 10..30 {
            line(&h, ana, &format!("07:{minute}"), &long);
        }
        write(&h, ana);
        h.run(&format!(
            "UPDATE wa_days SET note_path = '{ANA}',
                 wrote_hash = (SELECT wrote_hash FROM wa_days WHERE part = 1) WHERE part = 2"
        ));
        h.store()
            .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
            .unwrap();

        write_on(&h, ana, DAY).unwrap_err();

        assert!(read(&h, ANA).contains("# Ana B, 2026-12-04\n"));
    }

    /// A part left over is removed only while it holds what was looked at, with the same stand-in.
    #[test]
    fn a_part_left_over_that_changed_since_it_was_looked_at_is_not_removed() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        h.run(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             SELECT chat, day, 2, note_path, wrote_hash, rendered_at FROM wa_days",
        );
        h.store()
            .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
            .unwrap();

        write_on(&h, ana, DAY).unwrap_err();

        assert!(read(&h, ANA).contains("# Ana B, 2026-12-04\n"));
    }

    #[test]
    fn what_the_log_says_of_a_failure_carries_no_path() {
        let changed = io::Error::other("0-inbox/whatsapp/Quokka/2026-12-04.md changed");

        assert_eq!(
            format!("{:#}", unnamed(changed.into())),
            "brain could not write a chat's note and tries again: other error"
        );
        assert_eq!(
            format!("{:#}", unnamed(anyhow!("no rule"))),
            "brain could not write a chat's note and tries again: no rule"
        );
    }

    /// After a restore the lines are gone and the files are not: nothing writes such a day empty,
    /// or over with only what came since.
    #[test]
    fn a_restored_day_is_not_written_over() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        let whole = read(&h, ANA);
        h.run("DELETE FROM wa_lines; UPDATE wa_days SET wrote_hash = X''");

        write(&h, ana);

        assert_eq!(read(&h, ANA), whole);
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);

        line(&h, ana, "07:01", "two");
        write(&h, ana);
        assert_eq!(read(&h, ANA), whole);
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
    }

    #[test]
    fn nothing_is_written_before_the_review_or_of_a_chat_that_is_gone() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        h.run("UPDATE wa_account SET reviewed = 0");

        write(&h, ana);
        write(&h, ana + 100);

        assert!(!there(&h, "0-inbox"));
        assert!(parts(&h).is_empty());
        h.run("UPDATE wa_account SET reviewed = 1");
        assert_eq!(waiting(&h).len(), 1, "it is written once reviewed");
    }

    fn hold(h: &Home, n: u8, by: HeldBy, delete: Delete) {
        h.store()
            .wa_destroy(|tx| {
                tx.hold(&address(n), by, delete, Timestamp::UNIX_EPOCH, &|_| [0; 32])
                    .map(drop)
            })
            .unwrap();
    }

    /// A hold is asked again as the note is written: of the chat and sender of each line, and of
    /// whose words it quotes. A delete that waits for its yes writes nothing of them.
    #[test]
    fn nothing_a_hold_keeps_out_is_written() {
        // The chat itself, its delete waiting.
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "quokka");
        hold(&h, 1, HeldBy::Person, Delete::OnAYes);
        write(&h, ana);
        assert!(!there(&h, "0-inbox"));
        assert_eq!(texts(&h, "SELECT '' || count(*) FROM wa_stale"), ["1"]);

        // A group: a company's person's lines and quotes of them, and quotes of a held chat.
        for (by, delete, kept) in [
            (HeldBy::Crm, Delete::OnAYes, "09:02 Ana: mine\n"),
            (
                HeldBy::Person,
                Delete::OnAYes,
                "09:00 Bo: quokka-theirs\n09:02 Ana: mine\n",
            ),
        ] {
            let h = chats();
            let club = chat(&h, 3, "Ana");
            keep(
                &h,
                &Said {
                    sender: 2,
                    ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
                },
            );
            keep(
                &h,
                &Said {
                    quote: Some(("quokka-quoted", 2)),
                    ..said(club, "2026-12-04T07:02:00Z", "Ana", "mine")
                },
            );
            hold(&h, 2, by, delete);

            write(&h, club);

            let note = read(&h, ANA);
            assert!(
                note.ends_with(&format!("2026-12-04\n\n{kept}")),
                "{by:?} {note}"
            );
            assert!(!note.contains("quokka-quoted"), "{by:?}");
            assert_eq!(note.contains("- \"Bo\""), by == HeldBy::Person, "{note}");
        }
    }

    #[test]
    fn an_unhold_renders_the_days_the_hold_filtered() {
        let h = chats();
        let club = chat(&h, 3, "Ana");
        keep(
            &h,
            &Said {
                quote: Some(("quokka-quoted", 2)),
                ..said(club, "2026-12-04T07:02:00Z", "Ana", "mine")
            },
        );
        hold(&h, 2, HeldBy::Person, Delete::OnAYes);
        write(&h, club);
        assert!(!read(&h, ANA).contains("quokka-quoted"));
        assert!(waiting(&h).is_empty());

        let store = h.store();
        store
            .wa_write(|tx| {
                let held = [address(2).to_vec()];
                tx.ask_lift(&held, HeldBy::Person, None, Timestamp::UNIX_EPOCH)
            })
            .unwrap();
        let lifts = store.wa_lifts(Timestamp::UNIX_EPOCH).unwrap();
        store.wa_answer_lift(&lifts, true).unwrap();

        assert_eq!(waiting(&h), [(club, DAY.parse().unwrap())]);
        write(&h, club);
        assert!(read(&h, ANA).contains("quokka-quoted"));
    }

    /// A day that may hold words of someone kept out is the daemon's purge to settle.
    #[test]
    fn a_day_with_held_words_is_never_written() {
        for stopped in [0, 1] {
            let h = chats();
            let ana = chat(&h, 1, "Ana");
            line(&h, ana, "07:00", "one");
            write(&h, ana);
            let before = read(&h, ANA);
            line(&h, ana, "07:01", "two");
            h.run(&format!(
                "UPDATE wa_days SET held_words = 1, stopped = {stopped}"
            ));

            write(&h, ana);

            assert_eq!(read(&h, ANA), before, "stopped: {stopped}");
            assert_eq!(
                texts(&h, "SELECT '' || count(*) FROM wa_stale"),
                ["1"],
                "stopped: {stopped}"
            );
        }
    }

    /// What is queued for deleting would take what is written at it now.
    #[test]
    fn nothing_is_written_where_a_delete_is_queued() {
        for queued in [
            "0-inbox/whatsapp/Ana",
            "0-inbox/whatsapp/ana/2026-12-04.md",
            "0-inbox/whatsapp/ANA",
        ] {
            let h = chats();
            let ana = chat(&h, 1, "Ana");
            line(&h, ana, "07:00", "one");
            h.queue(queued);

            write(&h, ana);

            assert!(!there(&h, ANA), "{queued}");
            assert_eq!(waiting(&h).len(), 1, "{queued}");
            h.run("DELETE FROM wa_purge");
            h.queue("0-inbox/whatsapp/An");
            write(&h, ana);
            assert!(there(&h, ANA), "{queued}");
        }
    }

    #[test]
    fn a_chats_folder_is_a_name_every_system_takes() {
        for (name, dir) in [
            ("Ana", "Ana"),
            ("+15550001111", "+15550001111"),
            ("a/b\\c:d*e?f\"g<h>i|j", "a-b-c-d-e-f-g-h-i-j"),
            ("../..", "-"),
            ("..", "chat"),
            (" ._.hidden. . ", "hidden"),
            ("_archive", "archive"),
            ("a\u{0}b\u{1b}c", "abc"),
            ("two\nlines", "two lines"),
            ("", "chat"),
            ("CON", "chat-CON"),
            ("con.txt", "chat-con.txt"),
            ("Aux ", "chat-Aux"),
            ("nul .x", "chat-nul .x"),
            ("COM1", "chat-COM1"),
            ("lpt\u{b9}", "chat-lpt\u{b9}"),
            ("CONIN$", "chat-CONIN$"),
            ("PRN", "chat-PRN"),
            ("CONOUT$", "chat-CONOUT$"),
            ("COM12", "COM12"),
            ("Com", "Com"),
            ("Console", "Console"),
        ] {
            assert_eq!(plain_name(name), dir, "{name:?}");
        }
        // 80 bytes at most, never splitting a letter, and no dot or space left at the end.
        assert_eq!(plain_name(&"a".repeat(300)), "a".repeat(80));
        assert_eq!(plain_name(&"é".repeat(50)), "é".repeat(40));
        assert_eq!(plain_name(&format!("{}é", "a".repeat(79))), "a".repeat(79));
        assert_eq!(
            plain_name(&format!("{} . b", "a".repeat(78))),
            "a".repeat(78)
        );
    }

    /// Two chats never share a folder, however the disk compares names.
    #[test]
    fn a_folder_another_chat_has_in_any_spelling_gets_the_chats_short_hash() {
        let h = chats();
        let first = chat(&h, 1, "\u{c5}sa");
        // Lower case, and the ring written apart.
        let second = chat(&h, 2, "a\u{30a}SA");
        let third = chat(&h, 3, "a\u{30a}SA-03030303");
        let fourth = chat(&h, 4, "\u{e5}sa");
        for chat in [first, second, third, fourth] {
            line(&h, chat, "07:00", "one");
        }
        h.run("UPDATE wa_chats SET jid_hash = X'03030303' WHERE id = 4");

        for chat in [first, third, second, fourth] {
            write(&h, chat);
        }

        assert_eq!(
            texts(&h, "SELECT dir FROM wa_chats ORDER BY id"),
            [
                "\u{c5}sa",
                "a\u{30a}SA-02020202",
                "a\u{30a}SA-03030303",
                "\u{e5}sa-03030303-2"
            ]
        );
        // As a disk that ignores case may take them for one.
        for (one, other) in [("Stra\u{df}e", "STRASSE"), ("\u{3f4}", "\u{3b8}")] {
            assert_eq!(fold(one), fold(other), "{one} {other}");
        }
    }

    #[test]
    fn a_renamed_chat_keeps_its_folder_and_changes_its_header() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);

        h.store()
            .wa_write(|tx| tx.name_chat(ana, "Ana", "Ana B"))
            .unwrap();
        assert_eq!(waiting(&h).len(), 1);
        write(&h, ana);

        let note = read(&h, ANA);
        assert!(note.contains("chat: \"Ana B\"\n"), "{note}");
        assert!(note.contains("# Ana B, 2026-12-04\n"), "{note}");
        assert_eq!(texts(&h, "SELECT dir FROM wa_chats"), ["Ana"]);
        assert!(!there(&h, "0-inbox/whatsapp/Ana B"));
    }

    /// git as a person with no settings of their own runs it.
    fn git(root: &Path, args: &[&str]) -> String {
        let none = root.join("no-config");
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", &none)
            .env("GIT_CONFIG_GLOBAL", &none)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// A save folder can be a repository with a remote, here with the chat folder allowing all
    /// again.
    #[test]
    fn git_add_all_takes_nothing_from_the_chat_folder() {
        for (existing, kept) in [
            (None, "*\n"),
            (Some("# mine\n!*"), "# mine\n!*\n*\n"),
            (Some("*\r\n!keep\r\n"), "*\r\n!keep\r\n*\n"),
        ] {
            let h = chats();
            let root = &h.vault.root;
            git(root, &["init", "-q"]);
            let put = |rel: &str, text: &str| {
                write_atomic(root, Path::new(rel), text.as_bytes(), Privacy::Normal).unwrap();
            };
            if let Some(text) = existing {
                put("0-inbox/whatsapp/.gitignore", text);
            }
            put("0-inbox/mine.md", "mine\n");
            put("0-inbox/whatsapp/Ana/.gitignore", "!*\n!*.md\n");
            let ana = chat(&h, 1, "Ana");
            line(&h, ana, "07:00", "one");

            write(&h, ana);

            assert!(there(&h, ANA));
            git(root, &["add", "-A"]);
            assert_eq!(
                git(root, &["ls-files"]),
                "0-inbox/mine.md\n",
                "{existing:?}"
            );
            assert_eq!(
                read(&h, "0-inbox/whatsapp/.gitignore"),
                kept,
                "{existing:?}"
            );
        }
    }

    #[test]
    fn an_ignore_file_that_ends_with_the_rule_is_left_as_it_is() {
        let h = chats();
        let ignore = "0-inbox/whatsapp/.gitignore";
        let text = b"# mine\r\n*  \r\n\r\n";
        write_atomic(&h.vault.root, Path::new(ignore), text, Privacy::Normal).unwrap();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");

        write(&h, ana);

        assert_eq!(read(&h, ignore).as_bytes(), text);
        assert!(there(&h, ANA));

        // A later rule wins, so the rule that is not last is no rule.
        let undone = Path::new(ignore);
        write_atomic(&h.vault.root, undone, b"*\n!*.md\n", Privacy::Normal).unwrap();
        line(&h, ana, "07:01", "two");
        write(&h, ana);
        assert_eq!(read(&h, ignore), "*\n!*.md\n*\n");
    }

    /// With no rule keeping it out of git, no note is written, and the day waits.
    #[test]
    fn no_note_is_written_when_the_ignore_rule_cannot_be() {
        let h = chats();
        let ignore = h.vault.root.join("0-inbox/whatsapp/.gitignore");
        create_dir_private(ignore.parent().unwrap()).unwrap();
        create_dir_private(&ignore).unwrap();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");

        let error = write_on(&h, ana, DAY).unwrap_err();

        assert!(format!("{error:#}").contains(".gitignore"), "{error:#}");
        assert!(!there(&h, ANA));
        assert!(parts(&h).is_empty());
        assert_eq!(waiting(&h).len(), 1);
    }

    /// A part brain wrote before a later one failed stays recorded as brain's.
    #[test]
    fn a_part_written_before_a_failure_is_recorded() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let long = "x".repeat(60_000);
        for minute in 10..30 {
            line(&h, ana, &format!("07:{minute}"), &long);
        }
        write(&h, ana);
        // The second part's path reads, and is one no write takes.
        let second = "0-inbox/whatsapp/Ana/2026-12-04-2.md";
        let odd = "0-inbox/whatsapp/Ana/../Ana/2026-12-04-2.md";
        let at = |path: &str| {
            h.run(&format!(
                "UPDATE wa_days SET note_path = '{path}' WHERE part = 2"
            ));
        };
        at(odd);
        let called = |from: &str, to: &str| {
            h.store()
                .wa_write(|tx| tx.name_chat(ana, from, to))
                .unwrap();
        };
        called("Ana", "Ana B");

        write_on(&h, ana, DAY).unwrap_err();

        assert!(read(&h, ANA).contains("# Ana B, "));
        assert_eq!(waiting(&h).len(), 1);
        at(second);
        called("Ana B", "Ana C");
        write(&h, ana);
        assert!(read(&h, ANA).contains("# Ana C, "));
        assert!(read(&h, second).contains("# Ana C, "));
        assert_eq!(
            parts(&h),
            [format!("{DAY} 1 {ANA}"), format!("{DAY} 2 {second}")]
        );
    }

    /// Writes the day, and loses the record of it after its files are written, as a death or a
    /// failed commit there does. Marking the day rendered is the last thing a write records.
    fn cut(h: &Home, chat: i64) {
        h.run("CREATE TRIGGER cut BEFORE DELETE ON wa_stale BEGIN SELECT RAISE(ROLLBACK, 'cut'); END");
        write_on(h, chat, DAY).unwrap_err();
        h.run("DROP TRIGGER cut");
    }

    fn purge(h: &Home) {
        let mut idx = h.index();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        crate::whatsapp::purge(&h.dirs, &h.vault, &mut idx, Timestamp::UNIX_EPOCH).unwrap();
    }

    #[test]
    fn a_hold_after_a_cut_first_write_takes_the_note() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        cut(&h, ana);
        assert!(there(&h, ANA));

        hold(&h, 1, HeldBy::Person, Delete::Now);
        purge(&h);

        assert!(!there(&h, ANA));
    }

    /// A group with a line of Bo's, who the company's records may come to hold, and one of Ana's.
    fn group() -> (Home, i64) {
        let h = chats();
        let club = chat(&h, 3, "Ana");
        keep(
            &h,
            &Said {
                sender: 2,
                ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
            },
        );
        line(&h, club, "07:01", "mine");
        (h, club)
    }

    #[test]
    fn a_company_hold_after_a_cut_first_write_takes_their_words() {
        let (h, club) = group();
        cut(&h, club);

        hold(&h, 2, HeldBy::Crm, Delete::Now);
        purge(&h);

        assert!(!there(&h, ANA));
        write(&h, club);
        let note = read(&h, ANA);
        assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
    }

    #[test]
    fn a_write_cut_before_its_record_is_still_brains() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        line(&h, ana, "07:01", "two");
        cut(&h, ana);
        assert!(read(&h, ANA).ends_with("two\n"));
        line(&h, ana, "07:02", "three");

        write(&h, ana);

        assert!(read(&h, ANA).ends_with("three\n"));
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    }

    /// A part brain removed, with the record of that lost, was not deleted by the person.
    #[test]
    fn a_part_removed_before_its_record_does_not_stop_the_day() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let long = "x".repeat(60_000);
        for minute in 10..30 {
            line(&h, ana, &format!("07:{minute}"), &long);
        }
        write(&h, ana);
        let second = "0-inbox/whatsapp/Ana/2026-12-04-2.md";
        h.run("DELETE FROM wa_lines WHERE at > (SELECT min(at) FROM wa_lines)");
        cut(&h, ana);
        assert!(!there(&h, second));

        write(&h, ana);

        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
        assert!(waiting(&h).is_empty());
    }

    /// As far as a death between the record of what is to be written and the write gets.
    fn claimed(h: &Home, chat: i64) {
        let store = h.store();
        let save = store.save_folder(&h.vault_id()).unwrap();
        let day = DAY.parse().unwrap();
        let root = &h.vault.root;
        let pass = store
            .wa_write(|tx| {
                Ok(super::write(
                    tx,
                    root,
                    &save,
                    chat,
                    day,
                    Timestamp::UNIX_EPOCH,
                ))
            })
            .unwrap()
            .unwrap();
        assert!(pass == Pass::Claimed);
    }

    /// Such a death leaves nothing at the path, or what was there: neither is the person's doing.
    #[test]
    fn a_death_before_the_write_leaves_the_day_brains() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        claimed(&h, ana);
        assert!(!there(&h, ANA));

        write(&h, ana);
        assert!(read(&h, ANA).ends_with("one\n"));

        // And over a file of brain's that was never recorded as written.
        line(&h, ana, "07:01", "two");
        cut(&h, ana);
        line(&h, ana, "07:02", "three");
        claimed(&h, ana);
        line(&h, ana, "07:03", "four");
        write(&h, ana);
        assert!(read(&h, ANA).ends_with("four\n"));
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
    }

    #[test]
    fn a_file_the_person_deleted_stays_deleted_whatever_was_about_to_be_written() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        line(&h, ana, "07:01", "two");
        claimed(&h, ana);
        remove(&h.vault.root.join(ANA)).unwrap();

        write(&h, ana);

        assert!(!there(&h, ANA));
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA} stopped")]);
    }

    /// Nothing is written that is not on record: the trigger changes the line as the record is
    /// made.
    #[test]
    fn rows_that_change_before_the_write_are_recorded_first() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        h.run(
            "CREATE TRIGGER more AFTER INSERT ON wa_days
             BEGIN UPDATE wa_lines SET text = text || '!'; END",
        );

        write(&h, ana);

        assert!(!there(&h, ANA));
        assert_eq!(waiting(&h).len(), 1);
        write(&h, ana);
        assert!(read(&h, ANA).ends_with("one!\n"));
    }

    /// A hold can land between the two passes of a write.
    #[test]
    fn a_day_held_before_it_was_ever_written_is_written_without_them() {
        let (h, club) = group();
        claimed(&h, club);

        hold(&h, 2, HeldBy::Crm, Delete::Now);
        purge(&h);

        assert!(parts(&h).is_empty());
        write(&h, club);
        let note = read(&h, ANA);
        assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
    }

    #[test]
    fn a_company_hold_after_a_cut_removal_settles_the_part_that_is_gone() {
        let (h, club) = group();
        let long = "x".repeat(60_000);
        for minute in 10..30 {
            line(&h, club, &format!("07:{minute}"), &long);
        }
        write(&h, club);
        h.run("DELETE FROM wa_lines WHERE length(text) > 1000");
        cut(&h, club);
        assert_eq!(parts(&h).len(), 2);

        hold(&h, 2, HeldBy::Crm, Delete::Now);
        purge(&h);

        assert!(parts(&h).is_empty(), "{:?}", parts(&h));
        assert!(!there(&h, ANA));
    }

    fn turn(h: &Home, renderer: &mut Renderer, millis: i64) -> anyhow::Result<()> {
        let now = Timestamp::from_millisecond(millis).unwrap();
        renderer.turn(&h.dirs, &h.vault, now)
    }

    #[test]
    fn render_runs_at_most_once_a_second_per_chat() {
        let h = chats();
        let (ana, club) = (chat(&h, 1, "Ana"), chat(&h, 2, "Club"));
        let mut renderer = Renderer::default();
        line(&h, ana, "07:00", "one");
        turn(&h, &mut renderer, 10_000).unwrap();
        assert!(read(&h, ANA).ends_with("one\n"));

        line(&h, ana, "07:01", "two");
        line(&h, club, "07:01", "club");
        turn(&h, &mut renderer, 10_999).unwrap();
        assert!(read(&h, ANA).ends_with("one\n"), "within the second");
        assert!(
            there(&h, "0-inbox/whatsapp/Club/2026-12-04.md"),
            "another chat"
        );

        turn(&h, &mut renderer, 11_000).unwrap();
        assert!(read(&h, ANA).ends_with("two\n"));

        // A clock set back holds nothing up.
        line(&h, ana, "07:02", "three");
        turn(&h, &mut renderer, 5_000).unwrap();
        assert!(read(&h, ANA).ends_with("three\n"));
    }

    /// A history sync brings many days at once, and the daemon has other work.
    #[test]
    fn a_turn_writes_fifty_days_newest_first() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let first: Date = "2026-09-01".parse().unwrap();
        for n in 0..51 {
            let day = first.checked_add(jiff::Span::new().days(n)).unwrap();
            keep(&h, &said(ana, &format!("{day}T07:00:00Z"), "Ana", "one"));
        }
        let mut renderer = Renderer::default();

        turn(&h, &mut renderer, 10_000).unwrap();

        assert_eq!(waiting(&h), [(ana, first)]);
        turn(&h, &mut renderer, 11_000).unwrap();
        assert!(waiting(&h).is_empty());
    }

    /// A line of the chat `chat` on each of `days` days from `first`. The days.
    fn days(h: &Home, chat: i64, first: &str, days: i64) -> Vec<Date> {
        let first: Date = first.parse().unwrap();
        (0..days)
            .map(|n| {
                let day = first.checked_add(jiff::Span::new().days(n)).unwrap();
                keep(h, &said(chat, &format!("{day}T07:00:00Z"), "Ana", "one"));
                day
            })
            .collect()
    }

    #[test]
    fn failing_days_do_not_starve_older_ones() {
        let h = chats();
        let (secret, club) = (chat(&h, 1, "Quokka"), chat(&h, 2, "Club"));
        h.put("0-inbox/whatsapp/Quokka");
        days(&h, secret, "2026-10-01", 50);
        days(&h, club, "2026-09-01", 1);
        let mut renderer = Renderer::default();

        turn(&h, &mut renderer, 10_000).unwrap_err();
        turn(&h, &mut renderer, 11_000).unwrap_err();

        assert!(there(&h, "0-inbox/whatsapp/Club/2026-09-01.md"));
    }

    /// More days wait than a turn takes: each is tried again in its turn, the one tried longest
    /// ago first.
    #[test]
    fn every_waiting_day_is_tried_again_in_its_turn() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        let all = days(&h, ana, "2026-09-01", 51);
        for day in &all {
            h.queue(&format!("0-inbox/whatsapp/Ana/{day}.md"));
        }
        let mut renderer = Renderer::default();
        turn(&h, &mut renderer, 10_000).unwrap();
        turn(&h, &mut renderer, 11_000).unwrap();
        let oldest = format!("0-inbox/whatsapp/Ana/{}.md", all[0]);
        h.run(&format!("DELETE FROM wa_purge WHERE path = '{oldest}'"));

        turn(&h, &mut renderer, 12_000).unwrap();
        turn(&h, &mut renderer, 13_000).unwrap();

        assert!(there(&h, &oldest));
    }

    #[test]
    fn a_day_that_was_written_at_last_is_among_the_newest_again() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        h.queue(ANA);
        let mut renderer = Renderer::default();
        turn(&h, &mut renderer, 10_000).unwrap();
        h.run("DELETE FROM wa_purge");
        turn(&h, &mut renderer, 11_000).unwrap();
        assert!(read(&h, ANA).ends_with("one\n"));
        days(&h, ana, "2026-09-01", 50);
        line(&h, ana, "07:01", "two");

        turn(&h, &mut renderer, 12_000).unwrap();

        assert!(read(&h, ANA).ends_with("two\n"));
    }

    /// A notes folder that is away has its files still, wherever it is.
    #[test]
    fn a_turn_waits_for_a_notes_folder_that_is_away() {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        let mut renderer = Renderer::default();
        turn(&h, &mut renderer, 10_000).unwrap();
        line(&h, ana, "07:01", "two");
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();

        let waited = turn(&h, &mut renderer, 20_000);

        let made = root.exists();
        rename_within(parent, &away, name).unwrap();
        waited.unwrap();
        assert!(!made);
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
        turn(&h, &mut renderer, 30_000).unwrap();
        assert!(read(&h, ANA).ends_with("two\n"));
    }

    /// The daemon's log names no chat and no path, and one chat's failure holds up no other.
    #[test]
    fn a_note_that_cannot_be_written_is_said_without_its_chat_or_path() {
        let h = chats();
        let (secret, club) = (chat(&h, 1, "Quokka"), chat(&h, 2, "Club"));
        // A folder brain cannot make: a file stands where it goes.
        h.put("0-inbox/whatsapp/Quokka");
        line(&h, secret, "07:00", "one");
        line(&h, club, "07:00", "one");

        let error = turn(&h, &mut Renderer::default(), 10_000).unwrap_err();

        let said = format!("{error:#}");
        assert!(said.contains("could not write a chat's note"), "{said}");
        assert!(
            !said.contains("Quokka") && !said.contains("0-inbox"),
            "{said}"
        );
        assert!(there(&h, "0-inbox/whatsapp/Club/2026-12-04.md"));
        assert_eq!(waiting(&h), [(secret, DAY.parse().unwrap())]);
    }

    /// A note brain stopped writing: the person's words are in its place, and a second line came.
    fn stopped() -> (Home, i64) {
        let h = chats();
        let ana = chat(&h, 1, "Ana");
        line(&h, ana, "07:00", "one");
        write(&h, ana);
        h.put(ANA);
        line(&h, ana, "07:01", "two");
        write(&h, ana);
        h.store().wa_ask_resume(ana, DAY.parse().unwrap()).unwrap();
        (h, ana)
    }

    fn again(h: &Home, chat: i64) -> anyhow::Result<()> {
        let mut idx = h.index();
        resume(
            &h.store(),
            &h.vault,
            &mut idx,
            chat,
            DAY.parse().unwrap(),
            Timestamp::UNIX_EPOCH,
        )
    }

    fn asked(h: &Home) -> usize {
        h.store().wa_resumes(&h.vault_id()).unwrap().len()
    }

    const ARCHIVED: &str = "_archive/0-inbox/whatsapp/Ana/2026-12-04.md";

    #[test]
    fn resume_archives_the_persons_file_and_writes_the_day_afresh() {
        let (h, ana) = stopped();
        // Said already, and to be said again if it is stopped again.
        h.run("UPDATE wa_days SET stop_told = 1");

        again(&h, ana).unwrap();

        assert_eq!(read(&h, ARCHIVED), "words");
        assert!(read(&h, ANA).ends_with("09:00 Ana: one\n09:01 Ana: two\n"));
        assert_eq!(parts(&h), [format!("{DAY} 1 {ANA}")]);
        assert_eq!(
            texts(&h, "SELECT stop_told || ' ' || resume_asked FROM wa_days"),
            ["0 0"]
        );
        assert!(waiting(&h).is_empty());
    }

    /// The archive of a save folder that is a repository is no way out to its remote.
    #[test]
    fn git_add_all_takes_nothing_after_a_resume() {
        let (h, ana) = stopped();
        let root = &h.vault.root;
        git(root, &["init", "-q"]);

        again(&h, ana).unwrap();

        assert!(there(&h, ARCHIVED));
        git(root, &["add", "-A"]);
        // The `.brain` file is the notes folder's own.
        assert_eq!(git(root, &["ls-files"]), ".brain\n");
    }

    /// With no rule keeping the archive out of git, nothing is moved there.
    #[test]
    fn nothing_is_archived_when_the_archive_cannot_be_kept_out_of_git() {
        let (h, ana) = stopped();
        let ignore = h.vault.root.join("_archive/0-inbox/whatsapp/.gitignore");
        create_dir_private(&ignore).unwrap();

        let error = again(&h, ana).unwrap_err();

        assert!(format!("{error:#}").contains(".gitignore"), "{error:#}");
        assert_eq!(read(&h, ANA), "words");
        assert!(!there(&h, ARCHIVED));
    }

    /// With the file gone there is nothing to archive, and a moved copy of a day without held
    /// words stays the person's to search.
    #[test]
    fn resume_writes_a_deleted_or_moved_day_again() {
        for moved in [false, true] {
            let (h, ana) = stopped();
            let root = &h.vault.root;
            h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            match moved {
                true => rename_within(root, Path::new(ANA), Path::new("kept.md")).unwrap(),
                false => remove(&root.join(ANA)).unwrap(),
            }

            again(&h, ana).unwrap();

            assert!(read(&h, ANA).ends_with("two\n"), "moved: {moved}");
            assert!(!there(&h, ARCHIVED), "moved: {moved}");
            assert!(kept_out(&h).is_empty(), "moved: {moved}");
        }
    }

    /// Nothing is moved unless the day can then be written.
    #[test]
    fn resume_waits_with_the_file_in_its_place() {
        for (what, sql, still_asked) in [
            ("not reviewed", "UPDATE wa_account SET reviewed = 0", 1),
            ("queued", "", 1),
            // The person's to put right, so the request is dropped.
            ("no ignore rule", "", 0),
            // A restored store has the day's file and not its lines.
            ("no lines", "DELETE FROM wa_lines", 0),
        ] {
            let (h, ana) = stopped();
            match what {
                "queued" => h.queue("0-inbox/whatsapp/ana"),
                "no ignore rule" => {
                    let ignore = h.vault.root.join("0-inbox/whatsapp/.gitignore");
                    remove(&ignore).unwrap();
                    create_dir_private(&ignore).unwrap();
                }
                _ => h.run(sql),
            }

            let done = again(&h, ana);

            assert_eq!(done.is_err(), what == "no ignore rule", "{what}");
            assert_eq!(read(&h, ANA), "words", "{what}");
            assert!(!there(&h, ARCHIVED), "{what}");
            assert_eq!(
                texts(&h, "SELECT '' || sum(resume_asked) FROM wa_days"),
                [still_asked.to_string()],
                "{what}"
            );
        }
        // A held chat is nobody's to write.
        let (h, ana) = stopped();
        hold(&h, 1, HeldBy::Person, Delete::OnAYes);
        again(&h, ana).unwrap();
        assert_eq!(read(&h, ANA), "words");
        assert_eq!(texts(&h, "SELECT '' || resume_asked FROM wa_days"), ["0"]);
        // And a chat that is gone is nothing to do.
        again(&h, ana + 100).unwrap();
        assert_eq!(asked(&h), 0);
    }

    fn status(h: &Home) -> String {
        crate::whatsapp::status(&h.dirs, Timestamp::UNIX_EPOCH)
            .unwrap()
            .unwrap()
    }

    const REFUSED: &str = "brain did not write the note of \"Ana\" for 2026-12-04 again: what is \
                           in its place could not be moved safely to the archive, perhaps \
                           because of a link. Put that right, then ask to resume that day again";

    /// A request that cannot be met is not left to be tried at every look, and the person, who was
    /// told brain was writing the day, is told it did not.
    #[cfg(unix)]
    #[test]
    fn a_resume_that_cannot_move_a_link_is_dropped_and_said() {
        let (h, ana) = stopped();
        let note = h.vault.root.join(ANA);
        remove(&note).unwrap();
        std::os::unix::fs::symlink(h.vault.root.join("theirs.md"), &note).unwrap();
        // The stop itself was said already.
        h.run("UPDATE wa_days SET stop_told = 1");

        again(&h, ana).unwrap_err();

        assert!(note.is_symlink());
        assert_eq!(asked(&h), 0);
        let said = status(&h);
        assert!(said.contains(REFUSED), "{said}");
        assert!(!said.contains("no longer writes"), "{said}");
        assert!(!status(&h).contains(REFUSED), "said once");
    }

    fn record_at(h: &Home, path: &str) -> String {
        texts(h, &format!("SELECT id FROM notes WHERE path = '{path}'")).remove(0)
    }

    fn kept_out(h: &Home) -> Vec<String> {
        texts(h, "SELECT note FROM wa_kept")
    }

    /// A day with a company's person's words in it is written without them, and a copy of the
    /// old one that was moved stays out.
    #[test]
    fn resume_takes_a_day_with_held_words_and_keeps_a_moved_copy_out() {
        // Whether anything has read the notes since the file was moved.
        for (stopped, seen) in [(0, true), (1, false)] {
            let h = chats();
            let club = chat(&h, 3, "Ana");
            keep(
                &h,
                &Said {
                    sender: 2,
                    ..said(club, "2026-12-04T07:00:00Z", "Bo", "quokka-theirs")
                },
            );
            line(&h, club, "07:01", "mine");
            write(&h, club);
            let mut idx = h.index();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            let moved = record_at(&h, ANA);
            rename_within(&h.vault.root, Path::new(ANA), Path::new("kept.md")).unwrap();
            if seen {
                idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
                assert_eq!(record_at(&h, "kept.md"), moved);
            }
            hold(&h, 2, HeldBy::Crm, Delete::Now);
            h.run(&format!(
                "UPDATE wa_days SET stopped = {stopped}, removing = 1, resume_asked = 1"
            ));

            again(&h, club).unwrap();

            let note = read(&h, ANA);
            assert!(note.ends_with("2026-12-04\n\n09:01 Ana: mine\n"), "{note}");
            assert_eq!(
                texts(&h, "SELECT stopped || held_words || removing FROM wa_days"),
                ["000"],
                "stopped: {stopped}"
            );
            assert_eq!(kept_out(&h), [moved], "stopped: {stopped}");
        }
    }

    /// A hold can land while a day is being resumed. The trigger stands in for it, marking the day
    /// as the index records where the file went.
    #[test]
    fn resume_keeps_a_moved_copy_out_when_a_hold_lands_during_it() {
        let (h, ana) = stopped();
        h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let moved = record_at(&h, ANA);
        rename_within(&h.vault.root, Path::new(ANA), Path::new("kept.md")).unwrap();
        h.run(
            "CREATE TRIGGER a_hold AFTER INSERT ON history WHEN NEW.what = 'moved'
             BEGIN UPDATE wa_days SET held_words = 1; END",
        );

        again(&h, ana).unwrap();

        assert_eq!(kept_out(&h), [moved]);
    }

    /// The record at the day's path is the new note's from now on, whatever was kept out as it.
    #[test]
    fn resume_lets_in_the_note_it_writes_anew() {
        let (h, ana) = stopped();
        let mut idx = h.index();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let theirs = record_at(&h, ANA);
        h.run(&format!("INSERT INTO wa_kept(note) VALUES ('{theirs}')"));

        again(&h, ana).unwrap();

        assert!(kept_out(&h).is_empty(), "{:?}", kept_out(&h));
    }

    /// The index loses what it read of the old note in the same step that lets the day back in.
    #[test]
    fn resume_leaves_nothing_of_the_old_note_in_the_index() {
        let (h, ana) = stopped();
        h.index().reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let read_words = || {
            brain_index::db::open(
                &h.dirs.data.join(brain_index::files::INDEX),
                brain_index::db::INDEX_MIGRATIONS,
                brain_index::db::Durability::Normal,
            )
            .unwrap()
            .query_row(
                "SELECT count(*) FROM notes_content WHERE body LIKE '%words%'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(read_words(), 1);
        h.run("UPDATE wa_days SET held_words = 1");

        again(&h, ana).unwrap();

        assert_eq!(read_words(), 0);
    }

    /// With every line gone the person's file is still archived and the held words forgotten.
    #[test]
    fn resume_of_a_held_day_with_nothing_left_writes_nothing() {
        let (h, ana) = stopped();
        h.run("DELETE FROM wa_lines; UPDATE wa_days SET held_words = 1");

        again(&h, ana).unwrap();

        assert!(!there(&h, ANA));
        assert_eq!(read(&h, ARCHIVED), "words");
        assert!(parts(&h).is_empty());
    }
}
