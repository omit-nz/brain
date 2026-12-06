//! The holds, kept in a file beside the store as well as in it. The store is lost to a restore
//! from an older copy, a fresh one or a deletion; the file is outside it and its copies, so a
//! chat or a person that was held stays held. It says what the store keeps for a hold: the keyed
//! hashes, who held, the hash of the chat's name, and the print of the Names key they are taken
//! under. Never a name, a number or a key.
//!
//! The store is the one place holds are read. The file is written from it, in the transaction
//! that changes them and before it commits, so a hold is not promised until the file has it; and
//! it mends the store once, at the next open. Where the two differ the held side wins.

use std::fmt::Write as _;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::fs::{Privacy, write_atomic};
use rusqlite::{OptionalExtension, params};

use super::{Delete, HeldBy, NAMES_PRINT, WaTx};
use crate::files;
use crate::store::Store;

const HEADER: &str = "brain whatsapp holds";

/// A hold as the file says it.
struct Entry {
    jid_hash: Vec<u8>,
    by: HeldBy,
    name_hash: Option<Vec<u8>>,
}

/// What the file says.
struct Said {
    print: Option<String>,
    holds: Vec<Entry>,
}

/// The file's text, empty when there is none.
fn read(data: &Path) -> anyhow::Result<String> {
    match fs::read_to_string(data.join(files::HOLDS)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        text => text.with_context(|| format!("reading {}", files::HOLDS)),
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn parse(text: &str) -> anyhow::Result<Said> {
    let mut said = Said {
        print: None,
        holds: Vec::new(),
    };
    let unread = || {
        anyhow::anyhow!(
            "{} is not brain's record of the chats you hold; brain goes no further until it \
             is, or it is deleted",
            files::HOLDS
        )
    };
    let mut lines = text.lines();
    if !text.is_empty() && lines.next() != Some(HEADER) {
        return Err(unread());
    }
    for line in lines {
        if let Some(print) = line.strip_prefix("names ") {
            said.print = Some(print.to_owned());
            continue;
        }
        let fields: Vec<&str> = line.split(' ').collect();
        let &["hold", jid_hash, by, name_hash] = &fields[..] else {
            return Err(unread());
        };
        let name_hash = match name_hash {
            "-" => None,
            hash => Some(unhex(hash).ok_or_else(unread)?),
        };
        said.holds.push(Entry {
            jid_hash: unhex(jid_hash).ok_or_else(unread)?,
            by: HeldBy::ALL
                .into_iter()
                .find(|held| held.name() == by)
                .ok_or_else(unread)?,
            name_hash,
        });
    }
    Ok(said)
}

impl WaTx<'_> {
    /// The holds of this store as the file says them: nothing when there are none.
    fn holds_text(&self) -> anyhow::Result<String> {
        let mut st = self.0.prepare(
            "SELECT lower(hex(jid_hash)), held_by, CASE WHEN name_hash IS NULL THEN '-' ELSE lower(hex(name_hash)) END
             FROM wa_holds ORDER BY jid_hash, held_by",
        )?;
        let rows: Vec<(String, String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        if rows.is_empty() {
            return Ok(String::new());
        }
        let mut text = format!("{HEADER}\n");
        if let Some(print) = self.meta(NAMES_PRINT)? {
            writeln!(text, "names {print}")?;
        }
        for (jid_hash, by, name_hash) in rows {
            writeln!(text, "hold {jid_hash} {by} {name_hash}")?;
        }
        Ok(text)
    }

    fn meta(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    /// Makes the file say what this store holds, when it does not already.
    pub(super) fn keep_holds(&self, data: &Path) -> anyhow::Result<()> {
        let held = self.holds_text()?;
        if held != read(data)? {
            write_atomic(
                data,
                Path::new(files::HOLDS),
                held.as_bytes(),
                Privacy::Private,
            )
            .with_context(|| format!("writing {}", files::HOLDS))?;
        }
        Ok(())
    }

    /// Holds what `said` holds that this store does not, as a hold does for a chat brain has
    /// found the folder of: what it has of the chat waits for a yes. The Names key's print comes
    /// back with them, so that holds are never read under another key.
    fn take_holds(&self, said: &Said) -> anyhow::Result<()> {
        if let Some(print) = &said.print
            && self.meta(NAMES_PRINT)?.is_none()
        {
            self.0.execute(
                "INSERT INTO meta(key, value) VALUES (?1, ?2)",
                [NAMES_PRINT, print],
            )?;
        }
        for hold in &said.holds {
            let held: bool = self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM wa_holds WHERE jid_hash = ?1 AND held_by = ?2)",
                params![hold.jid_hash, hold.by.name()],
                |r| r.get(0),
            )?;
            if !held {
                let named = hold.name_hash.as_deref();
                self.place_named(
                    &hold.jid_hash,
                    hold.by,
                    Delete::OnAYes,
                    SystemClock.now(),
                    named,
                )?;
            }
        }
        Ok(())
    }
}

impl Store {
    /// Holds what the file says is held and the store does not. Most opens find the two telling
    /// the same, and wait for no writer.
    pub(crate) fn mend_holds(&self) -> anyhow::Result<()> {
        let same = self
            .wa_read(|tx| tx.holds_text())
            .and_then(|held| Ok(held == read(&self.data)?));
        if same.unwrap_or(false) {
            return Ok(());
        }
        self.wa_destroy(|tx| tx.take_holds(&parse(&read(&self.data)?)?))
    }
}
