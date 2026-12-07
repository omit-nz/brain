//! The store's WhatsApp tables. `wa_session` is the port's storage and only bytes here: its caller
//! hashes the keys and seals the values.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::Context;
use brain_note::Layout;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::people::{self, Name, Scope, Verdict};
use crate::store::{PATHS, Store, found};
use crate::{Index, db};

mod holds_file;

/// How long a write waits for other writers, retrying, before it fails: a message not stored is
/// not acknowledged, so waiting beats failing.
pub const WAIT: Duration = Duration::from_secs(30);

/// How long an edit waits for the message it changes.
const PARKED_FOR: SignedDuration = SignedDuration::from_hours(7 * 24);

/// The file in a chat's folder that says brain made it, and for which chat. The walk of notes
/// passes over its dot, and the folder's ignore rule keeps it out of git.
pub const MARKER: &str = ".brain-chat";

/// What a chat's folder says of whose it is: a digest of the chat's keyed hash, so that the hash
/// itself stays in the store.
pub fn folder_mark(jid_hash: &[u8]) -> [u8; 32] {
    let marked = [b"brain chat folder\0", jid_hash].concat();
    Sha256::digest(marked).into()
}

/// The linked account's row.
#[derive(Debug, PartialEq, Eq)]
pub struct WaAccount {
    /// The vault its chats belong to.
    pub vault: String,
    pub state: WaState,
    /// When WhatsApp's temporary ban of it ends.
    pub ban_until: Option<Timestamp>,
    /// What was asked of the daemon and not yet done.
    pub request: Option<WaRequest>,
    /// When that was asked, or when the link it started began.
    pub asked_at: Option<Timestamp>,
    /// The last digits of the linked number.
    pub number_tail: Option<String>,
    /// Whether the person has said which chats to keep out, since this link was made.
    pub reviewed: bool,
}

/// What a door asks the daemon to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaRequest {
    Link,
    Unlink,
    /// An unlink is done, and the person is asked whether to delete every line brain stored.
    Erase,
}

impl WaRequest {
    const ALL: [WaRequest; 3] = [WaRequest::Link, WaRequest::Unlink, WaRequest::Erase];

    fn name(self) -> &'static str {
        match self {
            WaRequest::Link => "linking",
            WaRequest::Unlink => "unlink",
            WaRequest::Erase => "erase",
        }
    }
}

/// The `meta` key of the print of the Names key the holds are hashed under.
pub const NAMES_PRINT: &str = "whatsapp.names";

/// The `meta` key of what last went wrong with the link, as a person is told it.
const SAID: &str = "whatsapp.said";

/// A voice note waiting for its words.
#[derive(Debug, PartialEq, Eq)]
pub struct WaVoice {
    pub msg_id: String,
    /// The way to its audio, sealed.
    pub media_ref: Vec<u8>,
}

/// A linked id waiting for its number.
#[derive(Debug, PartialEq, Eq)]
pub struct WaPendingLid {
    /// The hash a hold of the id is matched on.
    pub hash: Vec<u8>,
    /// The id, sealed.
    pub sealed: Vec<u8>,
    pub tries: u32,
}

/// A chat brain has lines of.
#[derive(Debug, PartialEq, Eq)]
pub struct WaChat {
    pub id: i64,
    pub name: String,
    pub group: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaState {
    Linking,
    Linked,
    Unlinked,
    /// Stopped until the person links again, with the session kept.
    Attention,
}

impl WaState {
    const ALL: [WaState; 4] = [
        WaState::Linking,
        WaState::Linked,
        WaState::Unlinked,
        WaState::Attention,
    ];

    fn name(self) -> &'static str {
        match self {
            WaState::Linking => "linking",
            WaState::Linked => "linked",
            WaState::Unlinked => "unlinked",
            WaState::Attention => "attention",
        }
    }
}

/// Who holds a chat: the person, or the company's own records, which name it by its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    Person,
    Crm,
}

impl HeldBy {
    const ALL: [HeldBy; 2] = [HeldBy::Person, HeldBy::Crm];

    fn name(self) -> &'static str {
        match self {
            HeldBy::Person => "person",
            HeldBy::Crm => "crm",
        }
    }
}

/// When what brain has of a chat being held goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delete {
    Now,
    OnAYes,
}

/// A day note with held words that brain may still own.
#[derive(Debug)]
pub struct WaDay {
    pub id: i64,
    /// Where brain wrote it.
    pub path: String,
    pub left: WaLeft,
    /// Whether the file that was at its path has been seen somewhere else.
    pub moved: bool,
    /// Whether brain has said it is deleting the file and not recorded that it did.
    pub removing: bool,
}

/// An unhold waiting for its yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaLift {
    pub jid_hash: Vec<u8>,
    pub by: HeldBy,
    /// The chat's name, when brain still has it.
    pub name: Option<String>,
    /// The last digits of the number the unhold named.
    pub tail: Option<String>,
    /// Whether it is a chat brain has deleted, and knew the name of.
    pub gone: bool,
    /// When it was asked.
    pub at: String,
}

/// What a chat's day notes are written under.
pub struct WaNoted {
    pub vault: String,
    pub jid_hash: Vec<u8>,
    pub name: String,
    pub group: bool,
    /// Its folder, once one was chosen.
    pub dir: Option<String>,
}

/// A line as its day note shows it.
pub struct WaShown {
    pub sender_name: String,
    /// Seconds since the epoch.
    pub at: i64,
    pub utc_offset: i32,
    pub text: String,
    pub quote: Option<String>,
    pub kind: String,
    pub edited: bool,
}

/// What a day's record says brain has left at its path, and is about to.
#[derive(Debug)]
pub struct WaLeft {
    /// The hash of what is recorded as there, empty for nothing.
    pub wrote: Vec<u8>,
    /// The hash of what brain said it was about to leave there, empty for no file; none once that
    /// is recorded as done.
    pub claim: Option<Vec<u8>>,
}

impl WaLeft {
    /// Whether the bytes that hash to `hash` are brain's.
    pub fn is(&self, hash: &[u8]) -> bool {
        self.wrote == hash || self.claim.as_deref() == Some(hash)
    }

    /// Whether no file at the path may be brain's own doing: it was about to write the first
    /// file there, or to remove the one there.
    pub fn may_be_gone(&self) -> bool {
        self.removes() || self.unwritten()
    }

    /// Whether brain said it was about to remove the file.
    pub fn removes(&self) -> bool {
        self.claim.as_ref().is_some_and(Vec::is_empty)
    }

    /// Whether brain said what it would write where nothing was, and never recorded it done.
    pub fn unwritten(&self) -> bool {
        self.wrote.is_empty() && self.claim.is_some()
    }
}

/// A file of a day, written or about to be.
pub struct WaPart {
    pub part: u32,
    pub path: String,
    pub left: WaLeft,
    /// Whether the person has made it theirs.
    pub stopped: bool,
    /// Whether words of someone kept out may be in it.
    pub held_words: bool,
}

/// A day brain no longer writes, or may not until it is settled whose words are in it.
pub struct WaStopped {
    pub chat: i64,
    pub name: String,
    pub group: bool,
    pub day: Date,
    /// Whether it was asked to be written again and could not be.
    pub resume_failed: bool,
}

/// The `kind` of a line whose message could not be decrypted: the one a resend replaces.
pub const UNREADABLE: &str = "unreadable";

/// A message as it is kept.
pub struct WaLine<'a> {
    pub chat: i64,
    /// The keyed hash of who wrote it.
    pub sender: &'a [u8],
    pub msg_id: &'a str,
    pub at: Timestamp,
    /// The day it belongs to, fixed when it arrived.
    pub day: Date,
    /// Seconds the zone `day` was fixed in was ahead of UTC then.
    pub utc_offset: i32,
    pub sender_name: &'a str,
    pub kind: &'a str,
    pub text: Option<&'a str>,
    /// What it replies to.
    pub quote: Option<WaQuote<'a>>,
    /// A voice note's way to its audio, sealed: the line waits to be transcribed.
    pub media_ref: Option<&'a [u8]>,
}

/// The start of what a line replies to, with the keyed hashes of the chat it was said in, under
/// either address and the one the quote is kept under first, and of who said it, and the id of
/// the message that was.
pub struct WaQuote<'a> {
    pub text: &'a str,
    pub chats: [&'a [u8]; 2],
    pub author: &'a [u8],
    pub id: &'a str,
}

/// The `kind` of a line its sender deleted, and of one a group's admin did.
pub const DELETED: &str = "deleted";
pub const REMOVED: &str = "removed";

/// The `kind` of a call's line, which is also what a note calls it. Its words are how long the
/// call lasted, or none when that was not told.
pub const VOICE_CALL: &str = "call: voice";
pub const VIDEO_CALL: &str = "call: video";

/// Another's name as a mark of brain's says it, with nothing in it that ends the mark or the
/// part of the mark the name is.
pub fn in_mark(name: &str) -> String {
    name.replace('[', "(").replace(']', ")").replace(',', ";")
}

/// The `kind` and the words of a line whose edit could not be read, or could not be told from
/// another.
pub const UNREAD: (&str, &str) = ("unread", "[could not read this edit]");

/// What is done to a line after it was said.
#[derive(Clone, Copy)]
pub enum WaChange<'a> {
    /// What it says now, and whether a hold keeps those words out of the store: they still tell
    /// this edit from another.
    Edit {
        kind: &'a str,
        text: &'a str,
        held: bool,
    },
    /// `DELETED` or `REMOVED`, and the offset of the zone the day it was made on is told in.
    Delete { kind: &'a str, utc_offset: i32 },
}

/// The line a change names: under either address of its chat, written under either of its
/// sender.
pub struct WaNamed<'a> {
    pub chats: [&'a [u8]; 2],
    pub senders: [&'a [u8]; 2],
    pub msg_id: &'a str,
}

/// Where a change is set aside, for a line brain does not have.
pub struct WaMissing<'a> {
    pub chat: i64,
    pub sender: &'a [u8],
    pub now: Timestamp,
}

/// One transaction over the WhatsApp tables.
pub struct WaTx<'a>(&'a Connection);

impl WaTx<'_> {
    /// Whether brain may record people going by `names`, read in the transaction a line is stored
    /// in, so that a no cannot slip in between.
    pub fn may_record(&self, names: &[Name]) -> Verdict {
        people::may_record_on(self.0, names, Scope::Record)
    }

    pub fn get(&self, key: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .prepare_cached("SELECT value FROM wa_session WHERE key = ?1")?
            .query_row([key], |r| r.get(0))
            .optional()?)
    }

    /// Every row whose key starts with `prefix`, in key order.
    pub fn scan(&self, prefix: &[u8]) -> anyhow::Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut st = self.0.prepare_cached(
            "SELECT key, value FROM wa_session
             WHERE key >= ?1 AND (?2 IS NULL OR key < ?2) ORDER BY key",
        )?;
        let rows = st.query_map(params![prefix, past(prefix)], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn put(&self, key: &[u8], value: &[u8]) -> anyhow::Result<()> {
        self.0
            .prepare_cached(
                "INSERT INTO wa_session(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?
            .execute(params![key, value])?;
        Ok(())
    }

    pub fn delete(&self, key: &[u8]) -> anyhow::Result<()> {
        self.0
            .prepare_cached("DELETE FROM wa_session WHERE key = ?1")?
            .execute([key])?;
        Ok(())
    }

    /// Holds, for `by`, the chat whose address hashes to `jid_hash`. What the store has of it,
    /// its name included, goes now, or with `OnAYes` waits for the person's yes in a window:
    /// `true` when there is something waiting. The name stays as what `name_hash` makes of it. A
    /// new hold ends an unhold that was asked for.
    pub fn hold(
        &self,
        jid_hash: &[u8],
        by: HeldBy,
        delete: Delete,
        now: Timestamp,
        name_hash: &dyn Fn(&str) -> [u8; 32],
    ) -> anyhow::Result<bool> {
        self.0.execute(
            "UPDATE wa_holds SET lift_at = NULL, lift_tail = NULL WHERE jid_hash = ?1",
            [jid_hash],
        )?;
        self.place(jid_hash, by, delete, now, name_hash)
    }

    /// `hold`, with whatever unhold was asked for left as it is.
    fn place(
        &self,
        jid_hash: &[u8],
        by: HeldBy,
        delete: Delete,
        now: Timestamp,
        name_hash: &dyn Fn(&str) -> [u8; 32],
    ) -> anyhow::Result<bool> {
        let name: Option<String> = self
            .0
            .query_row(
                "SELECT name FROM wa_chats WHERE jid_hash = ?1",
                [jid_hash],
                |r| r.get(0),
            )
            .optional()?;
        let named = name.map(|name| name_hash(&name));
        self.place_named(
            jid_hash,
            by,
            delete,
            now,
            named.as_ref().map(<[u8; 32]>::as_slice),
        )
    }

    /// `place`, for a chat that is called what hashes to `named`, when it is called anything.
    fn place_named(
        &self,
        jid_hash: &[u8],
        by: HeldBy,
        delete: Delete,
        now: Timestamp,
        named: Option<&[u8]>,
    ) -> anyhow::Result<bool> {
        self.claim_folders(jid_hash)?;
        self.0.execute(
            "INSERT INTO wa_holds(jid_hash, held_by) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![jid_hash, by.name()],
        )?;
        // Once the chat is gone, a second holder takes the name from the first.
        self.0.execute(
            "UPDATE wa_holds SET name_hash = coalesce(?2, (SELECT name_hash
                 FROM wa_holds WHERE jid_hash = ?1 AND name_hash IS NOT NULL))
             WHERE jid_hash = ?1",
            params![jid_hash, named],
        )?;
        let waits = delete == Delete::OnAYes && self.has_of(jid_hash)?;
        if waits {
            self.0.execute(
                "UPDATE wa_holds SET delete_pending = 1 WHERE jid_hash = ?1 AND held_by = ?2",
                params![jid_hash, by.name()],
            )?;
        } else {
            self.forget(jid_hash, now)?;
        }
        Ok(waits)
    }

    /// Whether `forget` would take anything but a name for the hold of `jid_hash`: of its own
    /// chat, or of what other chats keep of it.
    fn has_of(&self, jid_hash: &[u8]) -> anyhow::Result<bool> {
        let crm = self.held_by_company(jid_hash)?;
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_folders WHERE jid_hash = ?1)
                 OR EXISTS(SELECT 1 FROM wa_chats c WHERE c.jid_hash = ?1 AND (
                     EXISTS(SELECT 1 FROM wa_lines WHERE chat = c.id)
                     OR EXISTS(SELECT 1 FROM wa_pending WHERE chat = c.id)
                     OR EXISTS(SELECT 1 FROM wa_days WHERE chat = c.id)))
                 OR EXISTS(SELECT 1 FROM wa_lines WHERE quote_chat = ?1)
                 OR (?2 AND (EXISTS(SELECT 1 FROM wa_lines WHERE sender = ?1)
                     OR EXISTS(SELECT 1 FROM wa_lines WHERE quote_author = ?1)
                     OR EXISTS(SELECT 1 FROM wa_pending WHERE sender = ?1)))",
            params![jid_hash, crm],
            |r| r.get(0),
        )?)
    }

    /// The addresses held whose chats were called what hashes to `name_hash`.
    pub fn held_named(&self, name_hash: &[u8]) -> anyhow::Result<Vec<Vec<u8>>> {
        let mut st = self
            .0
            .prepare("SELECT DISTINCT jid_hash FROM wa_holds WHERE name_hash = ?1")?;
        let rows = st.query_map([name_hash], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Whether the company's records hold the address that hashes to `jid_hash`.
    fn held_by_company(&self, jid_hash: &[u8]) -> anyhow::Result<bool> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM wa_holds WHERE jid_hash = ?1 AND held_by = 'crm')",
            )?
            .query_row([jid_hash], |r| r.get(0))?)
    }

    /// Deletes what the store has of the held chat `jid_hash`, what quotes it included, and
    /// queues for the daemon what brain recorded writing of it: its day files and their copies in
    /// the archive, and the mark of each folder it made, then those folders for removal once
    /// nothing is left in them. Whatever else stands in a folder is not brain's and is not
    /// queued; the folders stay on record as the chat's, which keeps all that stands in them out
    /// of search while the chat is held. A number the company's records hold loses its lines in groups too, and what quotes
    /// them. A day with such words may have been edited since brain wrote it, so the daemon
    /// judges it by its file before anything of it goes. The words of the lines it takes are
    /// queued first, for the daemon to take out of past AI sessions.
    fn forget(&self, jid_hash: &[u8], now: Timestamp) -> anyhow::Result<()> {
        let crm = self.held_by_company(jid_hash)?;
        self.0.execute(
            "UPDATE wa_days SET held_words = 1 WHERE ?2 AND note_path <> ''
                 AND (chat, day) IN (SELECT chat, day FROM wa_lines WHERE sender = ?1)",
            params![jid_hash, crm],
        )?;
        // The chat's days go with it, and a file the person moved out of its folder stays,
        // whether or not the daemon has seen the move: from here its record is what keeps it out.
        self.0.execute(
            &format!(
                "INSERT OR IGNORE INTO wa_kept(note)
                 SELECT p.note FROM wa_days d JOIN wa_chats c ON c.id = d.chat
                     JOIN {PATHS} p ON p.path = d.note_path AND p.vault = c.vault
                 WHERE c.jid_hash = ?1 AND {WROTE}"
            ),
            [jid_hash],
        )?;
        self.0.execute(
            &format!(
                "INSERT INTO wa_purge(vault, path, queued_at)
                 SELECT vault, path, ?2 FROM (
                     SELECT f.vault AS vault, {FOLDER} || '/{MARKER}' AS path
                     FROM wa_folders f JOIN vaults v ON v.id = f.vault
                     WHERE f.jid_hash = ?1
                     UNION
                     SELECT c.vault, under || d.note_path
                     FROM (SELECT '' AS under UNION ALL SELECT ?3),
                         wa_days d JOIN wa_chats c ON c.id = d.chat
                     WHERE d.note_path <> '' AND {WROTE} AND c.jid_hash = ?1)
                 WHERE path IS NOT NULL"
            ),
            params![jid_hash, now.to_string(), archived()],
        )?;
        self.0.execute(
            &format!(
                "INSERT INTO wa_purge_dirs(vault, path)
                 SELECT f.vault, under || {FOLDER}
                 FROM (SELECT '' AS under UNION ALL SELECT ?2),
                     wa_folders f JOIN vaults v ON v.id = f.vault
                 WHERE f.jid_hash = ?1 AND {FOLDER} IS NOT NULL"
            ),
            params![jid_hash, archived()],
        )?;
        // The queue above takes the chat's notes out of the index and the traces whole.
        for table in ["wa_days", "wa_withdrawn"] {
            self.0.execute(
                &format!(
                    "DELETE FROM {table}
                     WHERE chat IN (SELECT id FROM wa_chats WHERE jid_hash = ?1)"
                ),
                [jid_hash],
            )?;
        }
        // The chat's folders stay on record, so that while it is held everything in them is out of
        // search, files of the person's too.
        self.0
            .execute("DELETE FROM wa_contacts WHERE jid_hash = ?1", [jid_hash])?;
        let theirs =
            "chat IN (SELECT id FROM wa_chats WHERE jid_hash = ?1) OR (?2 AND sender = ?1)";
        self.queue_quoted(
            theirs,
            &format!("{theirs} OR quote_chat = ?1 OR (?2 AND quote_author = ?1)"),
            params![jid_hash, crm],
        )?;
        for table in ["wa_lines", "wa_pending"] {
            self.0.execute(
                &format!("DELETE FROM {table} WHERE {theirs}"),
                params![jid_hash, crm],
            )?;
        }
        self.0
            .execute("DELETE FROM wa_chats WHERE jid_hash = ?1", [jid_hash])?;
        // What is left that quotes them is in other chats, and so is the day it was written in.
        let quoting = "quote_chat = ?1 OR (?2 AND quote_author = ?1)";
        self.0.execute(
            &format!(
                "UPDATE wa_days SET held_words = 1 WHERE note_path <> ''
                     AND (chat, day) IN (SELECT chat, day FROM wa_lines WHERE {quoting})"
            ),
            params![jid_hash, crm],
        )?;
        self.0.execute(
            &format!("UPDATE wa_lines SET {UNQUOTED} WHERE {quoting}"),
            params![jid_hash, crm],
        )?;
        self.0.execute(
            "UPDATE wa_holds SET delete_pending = 0 WHERE jid_hash = ?1",
            [jid_hash],
        )?;
        Ok(())
    }

    /// Deletes what the store has of every chat and saved name, by the delete of a hold: a chat is
    /// forgotten, not held, and is read afresh if it is linked again. The holds that stand stay.
    fn erase(&self, now: Timestamp) -> anyhow::Result<()> {
        let mut st = self
            .0
            .prepare("SELECT jid_hash FROM wa_chats UNION SELECT jid_hash FROM wa_contacts")?;
        let all: Vec<Vec<u8>> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for jid_hash in all {
            self.forget(&jid_hash, now)?;
        }
        Ok(())
    }

    /// A hold on either of the two addresses of one person holds the other. What the store has of
    /// the one that gains a hold waits for a yes, unless the company's records hold it. `true`
    /// when one of them gained a hold.
    pub fn link_holds(
        &self,
        a: &[u8],
        b: &[u8],
        now: Timestamp,
        name_hash: &dyn Fn(&str) -> [u8; 32],
    ) -> anyhow::Result<bool> {
        let mut gained = false;
        for (from, to) in [(a, b), (b, a)] {
            for by in [HeldBy::Person, HeldBy::Crm] {
                let new: bool = self.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM wa_holds WHERE jid_hash = ?1 AND held_by = ?3)
                         AND NOT EXISTS(
                             SELECT 1 FROM wa_holds WHERE jid_hash = ?2 AND held_by = ?3)",
                    params![from, to, by.name()],
                    |r| r.get(0),
                )?;
                if new {
                    let delete = match by {
                        HeldBy::Person => Delete::OnAYes,
                        HeldBy::Crm => Delete::Now,
                    };
                    self.place(to, by, delete, now, name_hash)?;
                    // An unhold asked of one address is asked of the other, so a yes ends both.
                    self.0.execute(
                        "UPDATE wa_holds SET (lift_at, lift_tail) = (SELECT lift_at, lift_tail
                             FROM wa_holds WHERE jid_hash = ?1 AND held_by = ?3)
                         WHERE jid_hash = ?2 AND held_by = ?3",
                        params![from, to, by.name()],
                    )?;
                    gained = true;
                }
            }
        }
        Ok(gained)
    }

    /// Whether anyone holds the chat whose address hashes to `jid_hash`.
    pub fn held(&self, jid_hash: &[u8]) -> anyhow::Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_holds WHERE jid_hash = ?1)",
            [jid_hash],
            |r| r.get(0),
        )?)
    }

    /// Whether a line `sender` wrote in `chat` is not to be stored: the chat is held, or the
    /// company's records hold its sender. Asked in the transaction that inserts the line, so a
    /// hold and an arriving message cannot pass each other.
    pub fn drops(&self, chat: &[u8], sender: &[u8]) -> anyhow::Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_holds
                 WHERE jid_hash = ?1 OR (jid_hash = ?2 AND held_by = 'crm'))",
            [chat, sender],
            |r| r.get(0),
        )?)
    }

    pub fn any_held(&self) -> anyhow::Result<bool> {
        Ok(self
            .0
            .query_row("SELECT EXISTS(SELECT 1 FROM wa_holds)", [], |r| r.get(0))?)
    }

    /// Every chat brain has anything of, held ones included, each with the hash of its address.
    pub fn chats(&self) -> anyhow::Result<Vec<(WaChat, Vec<u8>)>> {
        let mut st = self
            .0
            .prepare("SELECT id, name, is_group, jid_hash FROM wa_chats ORDER BY name, id")?;
        let rows = st.query_map([], |r| {
            let chat = WaChat {
                id: r.get(0)?,
                name: r.get(1)?,
                group: r.get(2)?,
            };
            Ok((chat, r.get(3)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Asks, for a window to answer, that the holds of `by` on `jid_hashes` be lifted: `false`
    /// when `by` holds none of them.
    pub fn ask_lift(
        &self,
        jid_hashes: &[Vec<u8>],
        by: HeldBy,
        tail: Option<&str>,
        now: Timestamp,
    ) -> anyhow::Result<bool> {
        let mut asked = false;
        for hash in jid_hashes {
            asked |= self.0.execute(
                "UPDATE wa_holds SET lift_at = ?1, lift_tail = ?2
                 WHERE jid_hash = ?3 AND held_by = ?4",
                params![now.to_string(), tail, hash, by.name()],
            )? > 0;
        }
        Ok(asked)
    }

    pub fn set_reviewed(&self) -> anyhow::Result<()> {
        self.0.execute("UPDATE wa_account SET reviewed = 1", [])?;
        Ok(())
    }

    /// The id of the chat whose address hashes to `jid_hash`, made under `name` in the linked
    /// account's vault when brain has none.
    pub fn chat(&self, jid_hash: &[u8], name: &str, group: bool) -> anyhow::Result<i64> {
        self.0
            .prepare_cached(
                "INSERT INTO wa_chats(vault, jid_hash, name, is_group)
                 SELECT vault, ?1, ?2, ?3 FROM wa_account WHERE true
                 ON CONFLICT(jid_hash) DO NOTHING",
            )?
            .execute(params![jid_hash, name, group])?;
        self.0
            .prepare_cached("SELECT id FROM wa_chats WHERE jid_hash = ?1")?
            .query_row([jid_hash], |r| r.get(0))
            .context("no WhatsApp account is linked, so its chat is in no vault")
    }

    /// Calls the group's chat at `jid_hash` `name`, its new subject, unless it is held. Its
    /// folder stays.
    pub fn rename_group(&self, jid_hash: &[u8], name: &str) -> anyhow::Result<()> {
        if !self.held(jid_hash)? {
            self.0.execute(
                "UPDATE wa_chats SET name = ?2 WHERE jid_hash = ?1",
                params![jid_hash, name],
            )?;
        }
        Ok(())
    }

    /// Calls the chat `chat` `to`, if it is still called `from`.
    pub fn name_chat(&self, chat: i64, from: &str, to: &str) -> anyhow::Result<()> {
        self.0
            .prepare_cached("UPDATE wa_chats SET name = ?3 WHERE id = ?1 AND name = ?2")?
            .execute(params![chat, from, to])?;
        Ok(())
    }

    /// Keeps `line`. A chat, sender and message id are one line: what arrives again changes
    /// nothing, unless the line could not be read until now. A line edited before it arrived says
    /// what the edit says, and one deleted before it arrived stays deleted.
    pub fn line(&self, line: &WaLine) -> anyhow::Result<()> {
        // What it said before the edit is not stored at all.
        let parked: Option<(String, String, i64)> = self
            .0
            .prepare_cached(
                "DELETE FROM wa_pending WHERE chat = ?1 AND sender = ?2 AND msg_id = ?3
                 RETURNING kind, text, edited_at",
            )?
            .query_row(params![line.chat, line.sender, line.msg_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let (kind, text, state, edited_at, media_ref) = match &parked {
            Some((kind, text, at)) => (
                kind.as_str(),
                Some(text.as_str()),
                "edited",
                Some(*at),
                None,
            ),
            None => (line.kind, line.text, "live", None, line.media_ref),
        };
        let quote = match &line.quote {
            Some(quote) if !self.taken_back(quote)? => Some(quote),
            _ => None,
        };
        self.0
            .prepare_cached(
                "INSERT INTO wa_lines(chat, sender, msg_id, at, day, sender_name, kind, text,
                     quote, quote_chat, quote_author, quote_id, voice, media_ref, utc_offset,
                     state, edited_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12,
                     CASE WHEN ?13 IS NULL THEN 'none' ELSE 'pending' END, ?13, ?15, ?16, ?17)
                 ON CONFLICT(chat, sender, msg_id) DO UPDATE SET
                     sender_name = excluded.sender_name, kind = excluded.kind,
                     text = excluded.text, quote = excluded.quote,
                     quote_chat = excluded.quote_chat, quote_author = excluded.quote_author,
                     quote_id = excluded.quote_id, voice = excluded.voice,
                     media_ref = excluded.media_ref
                 WHERE wa_lines.kind = ?14 AND excluded.kind <> ?14",
            )?
            .execute(params![
                line.chat,
                line.sender,
                line.msg_id,
                line.at.as_second(),
                line.day.to_string(),
                line.sender_name,
                kind,
                text,
                quote.map(|q| q.text),
                quote.map(|q| q.chats[0]),
                quote.map(|q| q.author),
                quote.map(|q| q.id),
                media_ref,
                UNREADABLE,
                line.utc_offset,
                state,
                edited_at,
            ])?;
        Ok(())
    }

    /// Whether the message `quote` quotes has been taken back since it was said.
    fn taken_back(&self, quote: &WaQuote) -> anyhow::Result<bool> {
        let [chat, other_chat] = quote.chats;
        Ok(self
            .0
            .prepare_cached(&format!("SELECT {}", taken_back("?1", "?2", "?3, ?4")))?
            .query_row(params![quote.id, quote.author, chat, other_chat], |r| {
                r.get(0)
            })?)
    }

    /// Does `to`, made `at` that many milliseconds after the epoch, to the line `of` names,
    /// wherever the store has it. What the line said before leaves it and every quote of it. An
    /// edit does the same to one waiting for the line, and a delete turns that into the line,
    /// deleted. An edit replaces no newer one, and nothing replaces a delete. The words a delete took are
    /// queued for past AI sessions; those an edit replaced are not.
    pub fn change(&self, of: &WaNamed, to: WaChange, at: i64) -> anyhow::Result<()> {
        let [chat, other_chat] = of.chats;
        let [sender, other_sender] = of.senders;
        let named = params![of.msg_id, sender, other_sender, chat, other_chat];
        if let WaChange::Delete { .. } = to {
            self.queue_quoted(
                NAMED,
                "quote_id = ?1 AND quote_author IN (?2, ?3) AND quote_chat IN (?4, ?5)",
                named,
            )?;
        }
        let mut days = match to {
            WaChange::Edit { kind, text, held } => {
                let edit = params![
                    of.msg_id,
                    sender,
                    other_sender,
                    chat,
                    other_chat,
                    kind,
                    if held { "" } else { text },
                    at,
                    UNREAD.0,
                    UNREAD.1,
                    text
                ];
                self.0
                    .prepare_cached(&format!(
                        "UPDATE wa_pending SET {SAYS} WHERE {NAMED} AND {TAKES}"
                    ))?
                    .execute(edit)?;
                self.days(
                    &format!(
                        "UPDATE wa_lines SET state = 'edited', {SAYS}, {UNHEARD}
                         WHERE {NAMED} AND state <> 'deleted' AND {TAKES}
                         RETURNING chat, day"
                    ),
                    edit,
                )?
            }
            WaChange::Delete { kind, utc_offset } => {
                // What waits is what keeps the first words out, so its place is kept, held or
                // not: this stores no words.
                self.0
                    .prepare_cached(&format!(
                        "{} FROM wa_pending WHERE {NAMED}",
                        deleted_line("chat, sender, msg_id", "?6", "?7", "?8")
                    ))?
                    .execute(params![
                        of.msg_id,
                        sender,
                        other_sender,
                        chat,
                        other_chat,
                        at,
                        utc_offset,
                        kind
                    ])?;
                self.0
                    .prepare_cached(&format!("DELETE FROM wa_pending WHERE {NAMED}"))?
                    .execute(named)?;
                self.days(
                    &format!(
                        "UPDATE wa_lines SET state = 'deleted', kind = ?6, text = '', {UNQUOTED},
                             {UNHEARD}
                         WHERE {NAMED} AND state <> 'deleted' RETURNING chat, day"
                    ),
                    params![of.msg_id, sender, other_sender, chat, other_chat, kind],
                )?
            }
        };
        days.extend(self.days(
            &format!(
                "UPDATE wa_lines SET {UNQUOTED}
                 WHERE quote_id = ?1 AND quote_author IN (?2, ?3) AND quote_chat IN (?4, ?5)
                 RETURNING chat, day"
            ),
            named,
        )?);
        self.withdrawn(&days)
    }

    /// Queues for the daemon to take out of past AI sessions the words of the lines `lines` names,
    /// and the quotes of those `quotes` names: what a person typed, and a quote unless it is a
    /// bare mention of a photo, a voice note or a file, which reads the same in every chat.
    fn queue_quoted(
        &self,
        lines: &str,
        quotes: &str,
        params: impl rusqlite::Params,
    ) -> anyhow::Result<()> {
        self.0.execute(
            &format!(
                "INSERT OR IGNORE INTO wa_quoted(words)
                 SELECT text FROM wa_lines WHERE kind = 'text' AND text <> '' AND ({lines})
                 UNION
                 SELECT quote FROM wa_lines WHERE quote NOT LIKE '[%' AND ({quotes})"
            ),
            params,
        )?;
        Ok(())
    }

    /// The days `sql`, a write that returns the chat and the day of each row, changed.
    fn days(&self, sql: &str, params: impl rusqlite::Params) -> anyhow::Result<Vec<(i64, Date)>> {
        let mut st = self.0.prepare_cached(sql)?;
        let rows = st.query_map(params, |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (chat, day) = row?;
            Ok((chat, day.parse()?))
        })
        .collect()
    }

    /// Records that the notes of `days` have words that were taken back, to be purged, again if
    /// they were before: as a new mark, so that a purge under way does not answer for these.
    fn withdrawn(&self, days: &[(i64, Date)]) -> anyhow::Result<()> {
        let mut st = self.0.prepare_cached(
            "INSERT OR REPLACE INTO wa_withdrawn(chat, day, path)
             SELECT chat, day, note_path FROM wa_days
             WHERE chat = ?1 AND day = ?2 AND note_path <> ''",
        )?;
        for (chat, day) in days {
            st.execute(params![chat, day.to_string()])?;
        }
        Ok(())
    }

    /// Says `lasted` on the line of the call `call_id` that `caller` started, if it says no
    /// length yet and no hold drops it: a hold stores nothing new.
    pub fn call_lasted(&self, call_id: &str, caller: &[u8], lasted: &str) -> anyhow::Result<()> {
        let found: Option<(i64, Vec<u8>)> = self
            .0
            .prepare_cached(
                "SELECT l.rowid, c.jid_hash FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
                 WHERE l.msg_id = ?1 AND l.sender = ?2 AND l.kind IN (?3, ?4) AND l.text = ''",
            )?
            .query_row(params![call_id, caller, VOICE_CALL, VIDEO_CALL], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((row, chat)) = found
            && !self.drops(&chat, caller)?
        {
            self.0.execute(
                "UPDATE wa_lines SET text = ?2 WHERE rowid = ?1",
                params![row, lasted],
            )?;
        }
        Ok(())
    }

    /// Whether the store has the line `of` names.
    pub fn has_line(&self, of: &WaNamed) -> anyhow::Result<bool> {
        let [chat, other_chat] = of.chats;
        let [sender, other_sender] = of.senders;
        Ok(self
            .0
            .prepare_cached(&format!(
                "SELECT EXISTS(SELECT 1 FROM wa_lines WHERE {NAMED})"
            ))?
            .query_row(
                params![of.msg_id, sender, other_sender, chat, other_chat],
                |r| r.get(0),
            )?)
    }

    /// Keeps `to` for the line `msg_id`, which has not arrived: an edit until it does, a delete
    /// for good, as a line that shows nowhere. `change` comes first, so an edit that already
    /// waits says what it should, and only starts its wait again.
    pub fn set_aside(
        &self,
        missing: &WaMissing,
        msg_id: &str,
        to: WaChange,
        at: i64,
    ) -> anyhow::Result<()> {
        match to {
            WaChange::Edit { kind, text, .. } => self.0.execute(
                "INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(chat, sender, msg_id) DO UPDATE SET parked_at = excluded.parked_at
                 WHERE excluded.edited_at >= wa_pending.edited_at",
                params![
                    missing.chat,
                    missing.sender,
                    msg_id,
                    kind,
                    text,
                    at,
                    missing.now.as_second()
                ],
            )?,
            WaChange::Delete { kind, utc_offset } => self.0.execute(
                &deleted_line("?1, ?2, ?3", "?4", "?5", "?6"),
                params![missing.chat, missing.sender, msg_id, at, utc_offset, kind],
            )?,
        };
        Ok(())
    }

    /// Whether the person has said which chats to keep out, so notes may be written.
    pub fn reviewed(&self) -> anyhow::Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_account WHERE reviewed)",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn noted(&self, chat: i64) -> anyhow::Result<Option<WaNoted>> {
        Ok(self
            .0
            .query_row(
                "SELECT vault, jid_hash, name, is_group, (SELECT dir FROM wa_folders f
                     WHERE f.vault = c.vault AND f.jid_hash = c.jid_hash)
                 FROM wa_chats c WHERE id = ?1",
                [chat],
                |r| {
                    Ok(WaNoted {
                        vault: r.get(0)?,
                        jid_hash: r.get(1)?,
                        name: r.get(2)?,
                        group: r.get(3)?,
                        dir: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// The chat folders of the vault `vault`.
    pub fn dirs(&self, vault: &str) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .0
            .prepare("SELECT dir FROM wa_folders WHERE vault = ?1")?;
        let rows = st.query_map([vault], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records `dir` of the vault `vault` as a folder of the chat `jid_hash`.
    pub fn record_folder(&self, vault: &str, dir: &str, jid_hash: &[u8]) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT INTO wa_folders(vault, dir, jid_hash) VALUES (?1, ?2, ?3)",
            params![vault, dir, jid_hash],
        )?;
        Ok(())
    }

    /// Records `dir`, found standing with the mark `mark`, as a folder of whoever that is. One of
    /// a chat held already had no say in that hold, so deleting it waits for a yes in a window.
    pub fn found_folder(&self, vault: &str, dir: &str, mark: &[u8]) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO wa_folders(vault, dir, mark) VALUES (?1, ?2, ?3)",
            params![vault, dir, mark],
        )?;
        let mut st = self.0.prepare("SELECT jid_hash FROM wa_holds")?;
        let held = st.query_map([], |r| r.get(0))?;
        for jid_hash in held.collect::<Result<Vec<Vec<u8>>, _>>()? {
            if self.claim_folders(&jid_hash)? {
                self.0.execute(
                    "UPDATE wa_holds SET delete_pending = 1 WHERE jid_hash = ?1",
                    [jid_hash],
                )?;
            }
        }
        Ok(())
    }

    /// Gives the chat `jid_hash` the folders found with its mark, in whichever vault, and says
    /// whether there were any. Which of them a vault has is `noted`'s to say.
    pub fn claim_folders(&self, jid_hash: &[u8]) -> anyhow::Result<bool> {
        let mut st = self
            .0
            .prepare_cached("UPDATE wa_folders SET jid_hash = ?1, mark = NULL WHERE mark = ?2")?;
        Ok(st.execute(params![jid_hash, folder_mark(jid_hash)])? > 0)
    }

    /// The lines of a day as its note may show them, in the order they were said: none a hold
    /// keeps out or without text, and no quote of what a hold keeps out.
    pub fn shown_lines(&self, chat: i64, day: Date) -> anyhow::Result<Vec<WaShown>> {
        let mut st = self.0.prepare_cached(
            "SELECT c.jid_hash, l.sender, coalesce(l.sender_name, ''), l.at, l.utc_offset, l.text,
                 l.quote, l.quote_chat, l.quote_author, l.kind, l.state = 'edited'
             FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
             WHERE l.chat = ?1 AND l.day = ?2 AND l.text IS NOT NULL ORDER BY l.at, l.rowid",
        )?;
        let mut rows = st.query(params![chat, day.to_string()])?;
        let mut shown = Vec::new();
        while let Some(r) = rows.next()? {
            let (at, sender): (Vec<u8>, Vec<u8>) = (r.get(0)?, r.get(1)?);
            if self.drops(&at, &sender)? {
                continue;
            }
            let quoted: (Option<String>, Option<Vec<u8>>, Option<Vec<u8>>) =
                (r.get(6)?, r.get(7)?, r.get(8)?);
            let quote = match quoted {
                (Some(text), Some(chat), Some(author)) if !self.drops(&chat, &author)? => {
                    Some(text)
                }
                _ => None,
            };
            shown.push(WaShown {
                sender_name: r.get(2)?,
                at: r.get(3)?,
                utc_offset: r.get(4)?,
                text: r.get(5)?,
                quote,
                kind: r.get(9)?,
                edited: r.get(10)?,
            });
        }
        Ok(shown)
    }

    /// What brain wrote of a day, a part a row.
    pub fn day_parts(&self, chat: i64, day: Date) -> anyhow::Result<Vec<WaPart>> {
        let mut st = self.0.prepare_cached(
            "SELECT part, note_path, wrote_hash, stopped, held_words, claim_hash FROM wa_days
             WHERE chat = ?1 AND day = ?2",
        )?;
        let rows = st.query_map(params![chat, day.to_string()], |r| {
            Ok(WaPart {
                part: r.get(0)?,
                path: r.get(1)?,
                left: WaLeft {
                    wrote: r.get(2)?,
                    claim: r.get(5)?,
                },
                stopped: r.get(3)?,
                held_words: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records that brain wrote the bytes that hash to `hash` as the part `part` of a day, at
    /// `path` in its vault.
    pub fn wrote_part(
        &self,
        chat: i64,
        day: Date,
        part: u32,
        path: &str,
        hash: &[u8],
        now: Timestamp,
    ) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(chat, day, part) DO UPDATE SET
                 wrote_hash = excluded.wrote_hash, rendered_at = excluded.rendered_at,
                 removing = 0, claim_hash = NULL",
            params![chat, day.to_string(), part, path, hash, now.to_string()],
        )?;
        Ok(())
    }

    /// Records what brain is about to do with the part `part` of a day at `path`, before it
    /// touches the file: a hold then finds the file, and brain knows it for its own.
    pub fn claim_part(
        &self,
        chat: i64,
        day: Date,
        part: u32,
        path: &str,
        left: &WaLeft,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, claim_hash, rendered_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(chat, day, part) DO UPDATE SET
                 wrote_hash = excluded.wrote_hash, claim_hash = excluded.claim_hash",
            params![
                chat,
                day.to_string(),
                part,
                path,
                left.wrote,
                left.claim,
                now.to_string()
            ],
        )?;
        Ok(())
    }

    /// The day is the person's now: brain writes it no more.
    pub fn stop_day(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.0.execute(
            "UPDATE wa_days SET stopped = 1 WHERE chat = ?1 AND day = ?2",
            params![chat, day.to_string()],
        )?;
        Ok(())
    }

    /// Forgets that the day was asked to be written again.
    pub fn drop_resume(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.0.execute(
            "UPDATE wa_days SET resume_asked = 0 WHERE chat = ?1 AND day = ?2",
            params![chat, day.to_string()],
        )?;
        Ok(())
    }

    /// Drops a request to write the day again that could not be met, to be told of.
    pub fn refuse_resume(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.0.execute(
            "UPDATE wa_days SET resume_asked = 0, resume_failed = 1, stop_told = 0
             WHERE chat = ?1 AND day = ?2",
            params![chat, day.to_string()],
        )?;
        Ok(())
    }

    /// Forgets everything brain wrote of the day, so that it is written as a new one.
    pub fn drop_day(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.0.execute(
            "DELETE FROM wa_days WHERE chat = ?1 AND day = ?2",
            params![chat, day.to_string()],
        )?;
        Ok(())
    }

    /// Keeps out for good the records that were moved from `path` in the vault `vault`: a note
    /// with held words that was moved.
    pub fn keep_moved(&self, vault: &str, path: &str) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO wa_kept(note)
             SELECT n.id FROM history h JOIN notes n ON n.id = h.note
                 JOIN sources s ON s.id = n.source
             WHERE h.old_path = ?2 AND s.vault = ?1",
            [vault, path],
        )?;
        Ok(())
    }

    /// Lets in again the record at `path` in the vault `vault`, for a note written anew there.
    pub fn unkeep(&self, vault: &str, path: &str) -> anyhow::Result<()> {
        self.0.execute(
            "DELETE FROM wa_kept WHERE note IN (
                 SELECT n.id FROM notes n JOIN sources s ON s.id = n.source
                 WHERE s.vault = ?1 AND n.path = ?2)",
            [vault, path],
        )?;
        Ok(())
    }

    /// The paths of the vault `vault` that a hold queued for deleting.
    pub fn queued(&self, vault: &str) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .0
            .prepare("SELECT path FROM wa_purge WHERE vault = ?1")?;
        let rows = st.query_map([vault], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Takes the day off the list of those waiting to be rendered.
    pub fn rendered(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.0
            .prepare_cached("DELETE FROM wa_stale WHERE chat = ?1 AND day = ?2")?
            .execute(params![chat, day.to_string()])?;
        Ok(())
    }

    /// Forgets that brain wrote the part `part` of a day.
    pub fn drop_part(&self, chat: i64, day: Date, part: u32) -> anyhow::Result<()> {
        self.0.execute(
            "DELETE FROM wa_days WHERE chat = ?1 AND day = ?2 AND part = ?3",
            params![chat, day.to_string(), part],
        )?;
        Ok(())
    }

    /// The id of the chat at `jid_hash`, when it has the line `msg_id` of `sender`, or an edit
    /// waiting for it.
    pub fn chat_with(
        &self,
        jid_hash: &[u8],
        sender: &[u8],
        msg_id: &str,
    ) -> anyhow::Result<Option<i64>> {
        Ok(self
            .0
            .prepare_cached(
                "SELECT l.chat FROM wa_chats c JOIN wa_lines l ON l.chat = c.id
                 WHERE c.jid_hash = ?1 AND l.sender = ?2 AND l.msg_id = ?3
                 UNION ALL
                 SELECT p.chat FROM wa_chats c JOIN wa_pending p ON p.chat = c.id
                 WHERE c.jid_hash = ?1 AND p.sender = ?2 AND p.msg_id = ?3",
            )?
            .query_row(params![jid_hash, sender, msg_id], |r| r.get(0))
            .optional()?)
    }

    /// What the person's address book calls the address that hashes to `jid_hash`.
    pub fn contact(&self, jid_hash: &[u8]) -> anyhow::Result<Option<String>> {
        Ok(self
            .0
            .prepare_cached("SELECT name FROM wa_contacts WHERE jid_hash = ?1")?
            .query_row([jid_hash], |r| r.get(0))
            .optional()?)
    }

    /// Keeps `name` as what the address is called, in place of an older one only with `replace`,
    /// and calls its lines and its own chat so.
    pub fn name_contact(&self, jid_hash: &[u8], name: &str, replace: bool) -> anyhow::Result<()> {
        self.0.execute(
            "INSERT INTO wa_contacts(jid_hash, name) VALUES (?1, ?2)
             ON CONFLICT(jid_hash) DO UPDATE SET name = excluded.name WHERE ?3",
            params![jid_hash, name, replace],
        )?;
        self.show_contact(jid_hash)
    }

    fn show_contact(&self, jid_hash: &[u8]) -> anyhow::Result<()> {
        let Some(name) = self.contact(jid_hash)? else {
            return Ok(());
        };
        self.0.execute(
            "UPDATE wa_lines SET sender_name = ?2 WHERE sender = ?1 AND sender_name IS NOT ?2",
            params![jid_hash, name],
        )?;
        self.0.execute(
            "UPDATE wa_chats SET name = ?2
             WHERE jid_hash = ?1 AND name <> ?2",
            params![jid_hash, name],
        )?;
        Ok(())
    }

    /// Moves what the store has under the linked id that hashes to `lid` to its number's `pn`.
    /// Where a line or a chat is called `short`, the id's short form, it is called `number`.
    /// What a hold of either deletes by stays at the address it is under, where `forget` looks
    /// for it when the yes that is waited for comes. `true` when anything was kept under the id:
    /// words may then have been taken out of the store.
    pub fn readdress(
        &self,
        lid: &[u8],
        pn: &[u8],
        short: &str,
        number: &str,
    ) -> anyhow::Result<bool> {
        // Every pair a message says asks this, and most find nothing left under the id.
        let kept: bool = self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_chats WHERE jid_hash = ?1)
                 OR EXISTS(SELECT 1 FROM wa_lines WHERE sender = ?1)
                 OR EXISTS(SELECT 1 FROM wa_lines WHERE quote_author = ?1)
                 OR EXISTS(SELECT 1 FROM wa_lines WHERE quote_chat = ?1)
                 OR EXISTS(SELECT 1 FROM wa_pending WHERE sender = ?1)",
            [lid],
            |r| r.get(0),
        )?;
        if kept {
            self.catch_up(lid, pn)?;
        }
        // A company's hold deletes by who wrote.
        if !self.held_by_company(lid)? && !self.held_by_company(pn)? {
            // A message known under both is one line.
            self.outranked(
                "l.sender = ?1 AND p.sender = ?2 AND l.chat = p.chat",
                [lid, pn],
            )?;
            self.0.execute(
                "UPDATE OR IGNORE wa_lines SET sender = ?2,
                     sender_name = CASE sender_name WHEN ?3 THEN ?4 ELSE sender_name END
                 WHERE sender = ?1",
                params![lid, pn, short, number],
            )?;
            let twins = self.days(
                "DELETE FROM wa_lines WHERE sender = ?1 RETURNING chat, day",
                [lid],
            )?;
            self.withdrawn(&twins)?;
            self.0.execute(
                "UPDATE wa_lines SET quote_author = ?2 WHERE quote_author = ?1",
                params![lid, pn],
            )?;
            self.newer_edit(
                "l.sender = ?1 AND p.sender = ?2 AND l.chat = p.chat",
                [lid, pn],
            )?;
            self.0.execute(
                "UPDATE OR IGNORE wa_pending SET sender = ?2 WHERE sender = ?1",
                [lid, pn],
            )?;
            self.0
                .execute("DELETE FROM wa_pending WHERE sender = ?1", [lid])?;
        }
        self.readdress_chat(lid, pn, short, number)?;
        if kept {
            // What a reply under one address quoted, edited or deleted under the other.
            // The number's chat may be the linked id's still, one that stayed.
            let taken = taken_back(
                "wa_lines.quote_id",
                "wa_lines.quote_author",
                "wa_lines.quote_chat, iif(wa_lines.quote_chat = ?1, ?2, wa_lines.quote_chat)",
            );
            let quoting = self.days(
                &format!(
                    "UPDATE wa_lines SET {UNQUOTED}
                     WHERE (quote_author = ?1 OR quote_chat = ?1) AND quote_id IS NOT NULL
                         AND ({taken})
                     RETURNING chat, day"
                ),
                [pn, lid],
            )?;
            self.withdrawn(&quoting)?;
        }
        Ok(kept)
    }

    /// Does to every line of the person at `lid` and `pn` what was done under one of the two
    /// before brain knew they are one: an edit that waits, and a delete.
    fn catch_up(&self, lid: &[u8], pn: &[u8]) -> anyhow::Result<()> {
        let mut st = self.0.prepare_cached(
            "SELECT c.jid_hash, p.sender, p.msg_id, p.kind, p.text, p.edited_at, 0
             FROM wa_pending p JOIN wa_chats c ON c.id = p.chat
             WHERE p.sender IN (?1, ?2) OR c.jid_hash IN (?1, ?2)
             UNION ALL
             SELECT c.jid_hash, l.sender, l.msg_id, l.kind, NULL, l.at * 1000, l.utc_offset
             FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
             WHERE l.state = 'deleted' AND (l.sender IN (?1, ?2) OR c.jid_hash IN (?1, ?2))",
        )?;
        type Done = (Vec<u8>, Vec<u8>, String, String, Option<String>, i64, i32);
        let done: Vec<Done> = st
            .query_map([lid, pn], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        for (chat, sender, msg_id, kind, text, at, utc_offset) in done {
            let either = |hash| match hash == lid || hash == pn {
                true => [lid, pn],
                false => [hash, hash],
            };
            let of = WaNamed {
                chats: either(chat.as_slice()),
                senders: either(sender.as_slice()),
                msg_id: &msg_id,
            };
            match &text {
                None => {
                    let delete = WaChange::Delete {
                        kind: &kind,
                        utc_offset,
                    };
                    self.change(&of, delete, at)?;
                }
                Some(text) if self.has_line(&of)? => {
                    let edit = WaChange::Edit {
                        kind: &kind,
                        text,
                        held: false,
                    };
                    self.change(&of, edit, at)?;
                    let [chat, other_chat] = of.chats;
                    let [sender, other_sender] = of.senders;
                    self.0.execute(
                        &format!("DELETE FROM wa_pending WHERE {NAMED}"),
                        params![msg_id, sender, other_sender, chat, other_chat],
                    )?;
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Of two rows `l` and `p` that `twins` says are one message, deletes the one that says
    /// less: one that could not be read, an earlier edit or none, a delete that came before its
    /// message. `catch_up` has already done either row's delete to both.
    fn outranked(&self, twins: &str, params: [impl rusqlite::ToSql; 2]) -> anyhow::Result<()> {
        let rank = |row: &str| {
            format!(
                "({row}.kind <> '{UNREADABLE}', coalesce({row}.edited_at, 0),
                  {row}.text IS NOT NULL)"
            )
        };
        let [lower, higher] = [rank("p"), rank("l")];
        let gone = self.days(
            &format!(
                "DELETE FROM wa_lines WHERE rowid IN (
                     SELECT p.rowid FROM wa_lines p JOIN wa_lines l
                         ON l.msg_id = p.msg_id AND {twins}
                     WHERE {lower} < {higher})
                 RETURNING chat, day"
            ),
            rusqlite::params_from_iter(params),
        )?;
        self.withdrawn(&gone)
    }

    /// Of two waiting edits `l` and `p` that `twins` says are of one message, drops `p` when `l`
    /// is the newer.
    fn newer_edit(&self, twins: &str, params: [impl rusqlite::ToSql; 2]) -> anyhow::Result<()> {
        self.0.execute(
            &format!(
                "DELETE FROM wa_pending WHERE rowid IN (
                     SELECT p.rowid FROM wa_pending p JOIN wa_pending l
                         ON l.msg_id = p.msg_id AND {twins}
                     WHERE p.edited_at < l.edited_at)"
            ),
            rusqlite::params_from_iter(params),
        )?;
        Ok(())
    }

    /// `readdress`, for what is the chat's own. Every hold deletes by chat and by saved name, so
    /// a held one stays where it is.
    fn readdress_chat(
        &self,
        lid: &[u8],
        pn: &[u8],
        short: &str,
        number: &str,
    ) -> anyhow::Result<()> {
        if self.held(lid)? || self.held(pn)? {
            return Ok(());
        }
        // What the number is called already stays.
        self.0.execute(
            "UPDATE OR IGNORE wa_contacts SET jid_hash = ?2 WHERE jid_hash = ?1",
            params![lid, pn],
        )?;
        self.0
            .execute("DELETE FROM wa_contacts WHERE jid_hash = ?1", [lid])?;
        self.0.execute(
            "UPDATE wa_lines SET quote_chat = ?2 WHERE quote_chat = ?1",
            params![lid, pn],
        )?;
        self.0.execute(
            "UPDATE OR IGNORE wa_chats SET jid_hash = ?2,
                 name = CASE name WHEN ?3 THEN ?4 ELSE name END
             WHERE jid_hash = ?1",
            params![lid, pn, short, number],
        )?;
        // The folders move with the chat, and so do those of a chat the store has no row of.
        self.claim_folders(lid)?;
        self.0.execute(
            "UPDATE wa_folders SET jid_hash = ?2 WHERE jid_hash = ?1
                 AND NOT EXISTS(SELECT 1 FROM wa_chats WHERE jid_hash = ?1)",
            [lid, pn],
        )?;
        // Still there only when the number has a chat already. One brain has made nothing of yet
        // joins it.
        let both: Option<(i64, i64)> = self
            .0
            .query_row(
                "SELECT l.id, p.id FROM wa_chats l JOIN wa_chats p ON p.jid_hash = ?2
                 WHERE l.jid_hash = ?1
                     AND NOT EXISTS(SELECT 1 FROM wa_folders WHERE jid_hash = ?1)
                     AND NOT EXISTS(SELECT 1 FROM wa_days WHERE chat = l.id)",
                params![lid, pn],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((from, to)) = both {
            self.outranked(
                "l.chat = ?1 AND p.chat = ?2 AND l.sender = p.sender",
                [from, to],
            )?;
            self.0.execute(
                "UPDATE OR IGNORE wa_lines SET chat = ?2 WHERE chat = ?1",
                [from, to],
            )?;
            self.0
                .execute("DELETE FROM wa_lines WHERE chat = ?1", [from])?;
            self.newer_edit(
                "l.chat = ?1 AND p.chat = ?2 AND l.sender = p.sender",
                [from, to],
            )?;
            self.0.execute(
                "UPDATE OR IGNORE wa_pending SET chat = ?2 WHERE chat = ?1",
                [from, to],
            )?;
            self.0
                .execute("DELETE FROM wa_pending WHERE chat = ?1", [from])?;
            self.0
                .execute("DELETE FROM wa_chats WHERE id = ?1", [from])?;
        }
        self.show_contact(pn)
    }

    /// Keeps a linked id, sealed as `lid` under `lid_hash`, to be resolved to its number later,
    /// unless any of `hashes`, its chat's and its own, is held.
    pub fn pend_lid(
        &self,
        lid_hash: &[u8],
        lid: &[u8],
        hashes: &[&[u8]],
        now: Timestamp,
    ) -> anyhow::Result<()> {
        for hash in hashes {
            if self.held(hash)? {
                return Ok(());
            }
        }
        self.0.execute(
            "INSERT INTO wa_pending_lids(lid_hash, lid, first_seen, tries) VALUES (?1, ?2, ?3, 0)
             ON CONFLICT(lid_hash) DO NOTHING",
            params![lid_hash, lid, now.to_string()],
        )?;
        Ok(())
    }

    /// The linked ids still without a number.
    pub fn pending_lids(&self) -> anyhow::Result<Vec<WaPendingLid>> {
        let mut st = self
            .0
            .prepare("SELECT lid_hash, lid, tries FROM wa_pending_lids ORDER BY lid_hash")?;
        let rows = st.query_map([], |r| {
            Ok(WaPendingLid {
                hash: r.get(0)?,
                sealed: r.get(1)?,
                tries: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn drop_pending_lid(&self, lid_hash: &[u8]) -> anyhow::Result<()> {
        self.0.execute(
            "DELETE FROM wa_pending_lids WHERE lid_hash = ?1",
            [lid_hash],
        )?;
        Ok(())
    }

    /// Stops the linked ids that are held themselves from waiting.
    pub fn drop_held_lids(&self) -> anyhow::Result<()> {
        self.0.execute(
            "DELETE FROM wa_pending_lids WHERE lid_hash IN (SELECT jid_hash FROM wa_holds)",
            [],
        )?;
        Ok(())
    }
}

/// Marks the day of every row a day note is rendered from as it changes, so no write can leave a
/// note behind. The triggers are the connection's own, since the store carries none: every writer
/// of those rows comes through `Store`.
pub(crate) fn watch(conn: &Connection) -> rusqlite::Result<()> {
    // `ON CONFLICT`, since a trigger's `OR IGNORE` gives way to the upsert that fired it.
    // The next day's header links this one.
    let line = |row: &str| {
        format!(
            "INSERT INTO wa_stale(chat, day) VALUES ({row}.chat, {row}.day) ON CONFLICT DO NOTHING;
             INSERT INTO wa_stale(chat, day)
                 SELECT chat, day FROM wa_lines
                 WHERE chat = {row}.chat AND day = date({row}.day, '+1 day') LIMIT 1
                 ON CONFLICT DO NOTHING;"
        )
    };
    let (old, new) = (line("OLD"), line("NEW"));
    conn.execute_batch(&format!(
        "CREATE TEMP TRIGGER wa_line_new AFTER INSERT ON main.wa_lines BEGIN {new} END;
         -- A line changes chat only as its chat goes, one with no note.
         -- Not by what only the hearing of voice notes reads, which changes no note.
         CREATE TEMP TRIGGER wa_line_changed AFTER UPDATE OF chat, sender, msg_id, at, day,
             utc_offset, sender_name, kind, text, quote, quote_chat, quote_author, quote_id,
             state, edited_at ON main.wa_lines BEGIN {new} END;
         CREATE TEMP TRIGGER wa_line_gone AFTER DELETE ON main.wa_lines BEGIN {old} END;
         CREATE TEMP TRIGGER wa_day_gone AFTER DELETE ON main.wa_days BEGIN
             INSERT INTO wa_stale(chat, day) VALUES (OLD.chat, OLD.day) ON CONFLICT DO NOTHING;
         END;
         CREATE TEMP TRIGGER wa_chat_renamed AFTER UPDATE OF name ON main.wa_chats
         WHEN OLD.name IS NOT NEW.name BEGIN
             INSERT INTO wa_stale(chat, day)
                 SELECT DISTINCT chat, day FROM wa_lines WHERE chat = NEW.id
                 ON CONFLICT DO NOTHING;
         END;
         CREATE TEMP TRIGGER wa_chat_gone AFTER DELETE ON main.wa_chats BEGIN
             DELETE FROM wa_stale WHERE chat = OLD.id;
         END;
         -- What a hold kept out of notes may be shown again: of its chat, of what its address
         -- wrote, of what quotes it; and the next day's header, which links such a day.
         CREATE TEMP TRIGGER wa_hold_lifted AFTER DELETE ON main.wa_holds BEGIN
             INSERT INTO wa_stale(chat, day)
                 SELECT n.chat, n.day FROM wa_lines l
                     JOIN wa_chats c ON c.id = l.chat
                     JOIN wa_lines n ON n.chat = l.chat
                         AND n.day IN (l.day, date(l.day, '+1 day'))
                 WHERE OLD.jid_hash IN (c.jid_hash, l.sender, l.quote_chat, l.quote_author)
                 ON CONFLICT DO NOTHING;
         END;"
    ))
}

/// What a store brought back from a copy does not keep: the session, which has moved on since,
/// and what was said. Nothing renders until the person has seen the hold screen again. A day
/// brain wrote keeps that on record, as a hash no file has (a SHA-256 is 32 bytes), so its file is
/// no longer one brain may write over, and a hold or an erase still deletes it. A day whose file
/// was the person's keeps its empty hash.
pub(crate) fn restored(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(&format!(
        "DELETE FROM wa_session;
         DELETE FROM wa_pending_lids;
         DELETE FROM wa_lines;
         DELETE FROM wa_pending;
         UPDATE wa_days AS d SET wrote_hash = CASE WHEN {WROTE} THEN X'00' ELSE X'' END,
             claim_hash = NULL;
         UPDATE wa_account SET reviewed = 0;"
    ))
}

/// How often a voice note is tried.
const VOICE_TRIES: u32 = 3;

/// SQL for: the line gets no words, and keeps no way to its audio.
const UNHEARD: &str = "voice = 'none', media_ref = NULL";

/// SQL for: the line `l` of the chat `c` waits for its words and may have them.
const AWAITED: &str = "l.voice = 'pending' AND l.state = 'live' AND NOT EXISTS(
    SELECT 1 FROM wa_holds h
    WHERE h.jid_hash = c.jid_hash OR (h.jid_hash = l.sender AND h.held_by = 'crm'))";

/// SQL for: the store has a chat or a saved name.
const STORED: &str = "EXISTS(SELECT 1 FROM wa_chats) OR EXISTS(SELECT 1 FROM wa_contacts)";

/// SQL for: audio of the chat `c` may be fetched, as its vault's account is linked, to stay, and
/// its person has seen the hold screen.
const FETCHING: &str = "EXISTS(SELECT 1 FROM wa_account a WHERE a.vault = c.vault
    AND a.state = 'linked' AND a.reviewed AND a.request IS NOT 'unlink')";

/// The voice note to hear next, with its row and how often it was tried: none whose audio may not
/// be fetched.
fn due_voice(
    conn: &Connection,
    vault: &str,
    now: Timestamp,
) -> rusqlite::Result<Option<(i64, u32, WaVoice)>> {
    conn.prepare_cached(&format!(
        "SELECT l.rowid, l.voice_tries, l.msg_id, l.media_ref
         FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
         WHERE c.vault = ?1 AND l.voice_after <= ?2 AND {AWAITED} AND {FETCHING}
         ORDER BY l.at DESC LIMIT 1"
    ))?
    .query_row(params![vault, now.as_second()], |r| {
        let note = WaVoice {
            msg_id: r.get(2)?,
            media_ref: r.get(3)?,
        };
        Ok((r.get(0)?, r.get(1)?, note))
    })
    .optional()
}

/// SQL for: the row is of the line a `WaNamed` names, with its id as ?1, its senders as ?2 and
/// ?3 and its chats as ?4 and ?5.
const NAMED: &str = "msg_id = ?1 AND sender IN (?2, ?3) \
    AND chat IN (SELECT id FROM wa_chats WHERE jid_hash IN (?4, ?5))";

/// SQL for: the edit made at ?8 that says ?11 takes the words of the row. A later one does. So
/// does one made at the same time that says something else, as history's do, which give no time
/// of the edit: nothing says which came after. A row without words, and an edit that cannot be
/// read (?10), leave nothing to tell apart.
const TAKES: &str = "(coalesce(edited_at < ?8, 1) \
    OR edited_at = ?8 AND ?11 <> ?10 AND text NOT IN ('', ?10, ?11))";

/// SQL for: what the row `TAKES` then says: the edit, of kind ?6, or, when it cannot be told
/// which of the two is the later, neither, as ?9 and ?10.
const SAYS: &str = "kind = iif(edited_at IS ?8, ?9, ?6), \
    text = iif(edited_at IS ?8, ?10, ?7), edited_at = ?8";

/// SQL for: the start of a write of the line of a message brain has only the delete of, which
/// shows nowhere: `who` is its chat, sender and id, `at` the delete's time in milliseconds.
fn deleted_line(who: &str, at: &str, utc_offset: &str, kind: &str) -> String {
    format!(
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, utc_offset, kind, state)
         SELECT {who}, {at} / 1000, date({at} / 1000 + {utc_offset}, 'unixepoch'),
             {utc_offset}, {kind}, 'deleted'"
    )
}

/// SQL for: the message `id` that `author` said in the chat at one of `chats` has been edited or
/// deleted, so what a quote of it carries may be what its sender took back.
fn taken_back(id: &str, author: &str, chats: &str) -> String {
    let named = format!(
        "JOIN wa_chats c ON c.id = t.chat
         WHERE t.msg_id = {id} AND t.sender = {author} AND c.jid_hash IN ({chats})"
    );
    format!(
        "(EXISTS(SELECT 1 FROM wa_lines t {named} AND t.state <> 'live')
         OR EXISTS(SELECT 1 FROM wa_pending t {named}))"
    )
}

/// SQL for: brain does not write the day of the mark `w`, for now at least: its file is the
/// person's, or its chat is held.
const LEFT_ALONE: &str = "(EXISTS(SELECT 1 FROM wa_days d \
    WHERE d.chat = w.chat AND d.day = w.day AND d.stopped = 1) \
    OR EXISTS(SELECT 1 FROM wa_chats k JOIN wa_holds h ON h.jid_hash = k.jid_hash \
    WHERE k.id = w.chat))";

/// SQL for: a line keeps nothing of what it quoted.
const UNQUOTED: &str = "quote = NULL, quote_chat = NULL, quote_author = NULL, quote_id = NULL";

/// The folder `f` of a chat, in its vault `v`: null for a folder name that is not one plain
/// name, which would reach further than the chat.
const FOLDER: &str = "CASE WHEN f.dir NOT IN ('', '.', '..') \
    AND instr(f.dir, '/') = 0 AND instr(f.dir, '\\') = 0 \
    THEN CASE v.save_folder WHEN '' THEN '' ELSE v.save_folder || '/' END \
    || 'whatsapp/' || f.dir END";

/// SQL for: brain wrote the file of the day `d`, or said it was about to. A day whose record
/// only says a file of the person's stood where brain would have written has neither: that file
/// was never brain's.
const WROTE: &str = "(length(d.wrote_hash) > 0 OR length(d.claim_hash) > 0)";

/// Where the archive keeps a vault's path, as a prefix of it.
fn archived() -> String {
    format!("{}/", Layout::default().archive.display())
}

/// SQL for: the path `path` is `root` or inside it. A range, so that an index on `path` answers
/// it: `0` follows `/`.
fn at_or_under(path: &str, root: &str) -> String {
    format!("({path} = {root} OR {path} >= {root} || '/' AND {path} < {root} || '0')")
}

/// `readable`: the index's notes without those of a held chat, whole folders of them, files of the
/// person's in them included, those still to be deleted, and day notes with words of a sender the
/// company's records hold; such day notes and a held chat's wherever they were moved. A file
/// moved out of a held chat's folder is a note like any other. Every answer reads notes through it, so a hold takes them out before
/// any file goes. Its lists start from what is held, and each is made once a statement, so that
/// reading it costs what is held and not what brain has of other chats.
pub(crate) fn attach(conn: &Connection) -> rusqlite::Result<()> {
    let mine = "(SELECT value FROM main.meta WHERE key = 'vault')";
    // The chats held, whoever holds.
    let held = "store.wa_holds o CROSS JOIN store.wa_chats c ON c.jid_hash = o.jid_hash";
    conn.execute_batch(&format!(
        "CREATE TEMP VIEW held_days(note_path) AS
             SELECT d.note_path FROM {held} CROSS JOIN store.wa_days d ON d.chat = c.id
             WHERE c.vault = {mine}
             UNION ALL
             SELECT d.note_path FROM store.wa_days d CROSS JOIN store.wa_chats c ON c.id = d.chat
             WHERE d.held_words = 1 AND c.vault = {mine};
         CREATE TEMP VIEW withheld(path) AS
             SELECT path FROM store.wa_purge WHERE vault = {mine}
             UNION ALL
             SELECT {FOLDER} FROM store.wa_holds o
             CROSS JOIN store.wa_folders f ON f.jid_hash = o.jid_hash
             JOIN store.vaults v ON v.id = f.vault
             WHERE f.vault = {mine}
             UNION ALL
             SELECT note_path FROM held_days;
         CREATE TEMP VIEW readable AS
             SELECT n.* FROM main.notes n
             WHERE n.id NOT IN (
                 SELECT m.id FROM withheld w CROSS JOIN main.notes m ON {under})
             AND n.note NOT IN (
                 SELECT note FROM store.wa_kept
                 UNION ALL
                 SELECT h.note FROM held_days d
                 CROSS JOIN store.history h ON h.old_path = d.note_path)",
        under = at_or_under("m.path", "w.path")
    ))
}

impl Index {
    /// The paths of the notes `readable` leaves out, for whoever reads the vault's files itself.
    pub fn kept_out(&self) -> anyhow::Result<HashSet<String>> {
        let mut st = self
            .conn
            .prepare("SELECT path FROM main.notes EXCEPT SELECT path FROM readable")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// The first key after every key that starts with `prefix`; `None` when there is none.
fn past(prefix: &[u8]) -> Option<Vec<u8>> {
    let last = prefix.iter().rposition(|&b| b < 0xff)?;
    let mut end = prefix[..=last].to_vec();
    end[last] += 1;
    Some(end)
}

impl Store {
    /// Reads one snapshot of the WhatsApp tables.
    pub fn wa_read<T>(&self, f: impl FnOnce(&WaTx) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)?;
        f(&WaTx(&tx))
    }

    /// Runs `f` in one transaction that holds the write lock from its first read, so nothing it
    /// read changes before it commits. An error leaves nothing written.
    pub fn wa_write<T>(&self, f: impl FnOnce(&WaTx) -> anyhow::Result<T>) -> anyhow::Result<T> {
        self.conn.busy_timeout(WAIT)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let wa = WaTx(&tx);
        let done = f(&wa)?;
        // A hold is not promised until the file has it, so before the commit that makes it.
        wa.keep_holds(&self.data)?;
        tx.commit()?;
        Ok(done)
    }

    /// The newest voice note of the vault `vault` that is due to be heard, counted as tried
    /// before it is, so that whatever stops the try counts too. A note tried three times keeps
    /// no way to its audio.
    pub fn wa_voice_next(&self, vault: &str, now: Timestamp) -> anyhow::Result<Option<WaVoice>> {
        // Most looks find nothing, and wait for no writer.
        if due_voice(&self.conn, vault, now)?.is_none() {
            return Ok(None);
        }
        self.wa_write(|tx| {
            let Some((row, tries, note)) = due_voice(tx.0, vault, now)? else {
                return Ok(None);
            };
            if tries >= VOICE_TRIES {
                let given_up = format!("UPDATE wa_lines SET {UNHEARD} WHERE rowid = ?1");
                tx.0.execute(&given_up, [row])?;
                return Ok(None);
            }
            // An hour after the first try, a day after the second, and after the last only until
            // the next look gives it up.
            tx.0.execute(
                "UPDATE wa_lines SET voice_tries = voice_tries + 1, voice_after = ?2
                     + CASE voice_tries WHEN 0 THEN 3600 WHEN 1 THEN 86400 ELSE 0 END
                 WHERE rowid = ?1",
                params![row, now.as_second()],
            )?;
            Ok(Some(note))
        })
    }

    /// Whether the line whose way to its audio is `media_ref` still waits for its words, may have
    /// them, and may have its audio fetched.
    pub fn wa_voice_awaited(&self, media_ref: &[u8]) -> anyhow::Result<bool> {
        let awaited = format!(
            "SELECT EXISTS(SELECT 1 FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
             WHERE l.media_ref = ?1 AND {AWAITED} AND {FETCHING})"
        );
        Ok(self.conn.query_row(&awaited, [media_ref], |r| r.get(0))?)
    }

    /// Puts `text` on the line whose way to its audio is `media_ref`, if it still waits for its
    /// words and may have them.
    pub fn wa_voice_said(&self, media_ref: &[u8], text: &str) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                &format!(
                    "UPDATE wa_lines AS l SET text = ?2, voice = 'done', media_ref = NULL
                     FROM wa_chats c WHERE c.id = l.chat AND l.media_ref = ?1 AND {AWAITED}"
                ),
                params![media_ref, text],
            )?;
            Ok(())
        })
    }

    /// The days of the vault `vault` brain may render and has not since they changed, newest
    /// first.
    pub fn wa_stale(&self, vault: &str) -> anyhow::Result<Vec<(i64, Date)>> {
        let mut st = self.conn.prepare_cached(
            "SELECT s.chat, s.day FROM wa_stale s JOIN wa_chats c ON c.id = s.chat
             WHERE c.vault = ?1 AND EXISTS(SELECT 1 FROM wa_account WHERE reviewed)
                 AND NOT EXISTS(SELECT 1 FROM wa_holds h WHERE h.jid_hash = c.jid_hash)
                 AND NOT EXISTS(SELECT 1 FROM wa_days d
                     WHERE d.chat = s.chat AND d.day = s.day AND d.held_words = 1)
             ORDER BY s.day DESC, s.chat",
        )?;
        let rows = st.query_map([vault], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (chat, day) = row?;
            Ok((chat, day.parse()?))
        })
        .collect()
    }

    pub fn wa_account(&self) -> anyhow::Result<Option<WaAccount>> {
        type Row = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            bool,
        );
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT vault, state, ban_until, request, asked_at, number_tail, reviewed
                 FROM wa_account",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()?;
        row.map(
            |(vault, state, ban_until, request, asked_at, number_tail, reviewed)| {
                let state = WaState::ALL
                    .into_iter()
                    .find(|s| s.name() == state)
                    .with_context(|| {
                        format!("the WhatsApp account is in no state brain has: {state}")
                    })?;
                let request = request
                    .map(|asked| {
                        WaRequest::ALL
                            .into_iter()
                            .find(|r| r.name() == asked)
                            .with_context(|| format!("brain has no WhatsApp request {asked}"))
                    })
                    .transpose()?;
                Ok(WaAccount {
                    vault,
                    state,
                    ban_until: ban_until.map(|at| at.parse()).transpose()?,
                    request,
                    asked_at: asked_at.map(|at| at.parse()).transpose()?,
                    number_tail,
                    reviewed,
                })
            },
        )
        .transpose()
    }

    /// Asks the daemon for `what`, replacing an older request. It links nothing: the account's
    /// row, made when there is none, is `unlinked` until the daemon says otherwise, and an
    /// account that is not keeps its vault.
    pub fn wa_request(&self, vault: &str, what: WaRequest, now: Timestamp) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "INSERT INTO wa_account(id, vault, state, request, asked_at)
                 VALUES (1, ?1, 'unlinked', ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET request = ?2, asked_at = ?3,
                     vault = CASE WHEN state = 'unlinked' THEN ?1 ELSE vault END",
                params![vault, what.name(), now.to_string()],
            )?;
            Ok(())
        })
    }

    /// Drops the request, if it is still for `what`.
    pub fn wa_drop_request(&self, what: WaRequest) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET request = NULL WHERE request = ?1",
                [what.name()],
            )?;
            Ok(())
        })
    }

    /// Whether brain stores any chat or saved name, which an unlink leaves.
    pub fn wa_stored(&self) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {STORED}"), [], |r| r.get(0))?)
    }

    /// Ends an unlink, at `now`: with something stored the person is asked whether to delete it,
    /// and with nothing the request is simply done.
    pub fn wa_end_unlink(&self, now: Timestamp) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                &format!(
                    "UPDATE wa_account SET request = CASE WHEN {STORED} THEN ?2 END, asked_at = ?3
                     WHERE request = ?1"
                ),
                params![
                    WaRequest::Unlink.name(),
                    WaRequest::Erase.name(),
                    now.to_string()
                ],
            )?;
            Ok(())
        })
    }

    /// The person's answer to the ask of `WaRequest::Erase`, which it ends. A yes deletes what the
    /// store has of every chat and saved name, as a hold of each would, and holds none. It
    /// deletes nothing once another request has taken the ask's place.
    pub fn wa_answer_erase(&self, yes: bool, now: Timestamp) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            let asked = tx.0.execute(
                "UPDATE wa_account SET request = NULL WHERE request = ?1",
                [WaRequest::Erase.name()],
            )?;
            if yes && asked == 1 {
                tx.erase(now)?;
            }
            Ok(())
        })
    }

    /// Starts linking, for a yes in a window: nothing, and `false`, unless a link is still asked
    /// for. With no session kept the link is a new one, which nobody has reviewed.
    pub fn wa_start_linking(&self, now: Timestamp) -> anyhow::Result<bool> {
        self.wa_write(|tx| {
            let rows = tx.0.execute(
                "UPDATE wa_account SET state = 'linking', request = NULL, asked_at = ?1,
                     reviewed = reviewed AND EXISTS(SELECT 1 FROM wa_session)
                 WHERE request = ?2",
                params![now.to_string(), WaRequest::Link.name()],
            )?;
            Ok(rows == 1)
        })
    }

    /// Records a login of the number ending `tail`, for an account being linked or linked.
    pub fn wa_linked(&self, tail: &str) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET state = 'linked', number_tail = ?1
                 WHERE state IN ('linking', 'linked')",
                [tail],
            )?;
            Ok(())
        })
    }

    /// The chats brain has anything of, by name. A held chat is none of them.
    pub fn wa_chats(&self) -> anyhow::Result<Vec<WaChat>> {
        let mut st = self.conn.prepare(
            "SELECT id, name, is_group FROM wa_chats c WHERE NOT EXISTS(
                 SELECT 1 FROM wa_holds h WHERE h.jid_hash = c.jid_hash)
             ORDER BY name, id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(WaChat {
                id: r.get(0)?,
                name: r.get(1)?,
                group: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A transaction that deletes: what it took leaves the log too, so no copy stays in a file.
    pub fn wa_destroy<T>(&self, f: impl FnOnce(&WaTx) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let done = self.wa_write(f)?;
        self.wa_empty_log()?;
        Ok(done)
    }

    /// Takes what was deleted out of the log.
    pub fn wa_empty_log(&self) -> anyhow::Result<()> {
        db::forget_wal(&self.conn, "main")
    }

    /// The addresses whose deleting waits for a yes in a window, each with its chat when brain
    /// has one.
    pub fn wa_deletes_asked(&self) -> anyhow::Result<Vec<(Option<WaChat>, Vec<u8>)>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT c.id, c.name, c.is_group, h.jid_hash
             FROM wa_holds h LEFT JOIN wa_chats c ON c.jid_hash = h.jid_hash
             WHERE h.delete_pending = 1 ORDER BY c.name, c.id, h.jid_hash",
        )?;
        let rows = st.query_map([], |r| {
            let chat = match r.get(0)? {
                Some(id) => Some(WaChat {
                    id,
                    name: r.get(1)?,
                    group: r.get(2)?,
                }),
                None => None,
            };
            Ok((chat, r.get(3)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The person's answer about the addresses of `wa_deletes_asked`. A no keeps what brain has of
    /// them, and they stay held.
    pub fn wa_answer_delete(
        &self,
        jid_hashes: &[Vec<u8>],
        yes: bool,
        now: Timestamp,
    ) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for hash in jid_hashes {
                if yes && tx.held(hash)? {
                    tx.forget(hash, now)?;
                }
                tx.0.execute(
                    "UPDATE wa_holds SET delete_pending = 0 WHERE jid_hash = ?1",
                    [hash],
                )?;
            }
            Ok(())
        })
    }

    /// The unholds asked for at `since` or later. Older ones are dropped: nobody is still waiting
    /// for them.
    pub fn wa_lifts(&self, since: Timestamp) -> anyhow::Result<Vec<WaLift>> {
        let mut st = self.conn.prepare(
            "SELECT h.jid_hash, h.held_by, h.lift_at, h.lift_tail, c.name,
                 c.id IS NULL AND h.name_hash IS NOT NULL
             FROM wa_holds h LEFT JOIN wa_chats c ON c.jid_hash = h.jid_hash
             WHERE h.lift_at IS NOT NULL ORDER BY c.name, h.jid_hash",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?;
        let mut lifts = Vec::new();
        let mut stale = Vec::new();
        for row in rows {
            let (jid_hash, held_by, at, tail, name, gone) = row?;
            let by = HeldBy::ALL
                .into_iter()
                .find(|by| by.name() == held_by)
                .with_context(|| format!("brain has no holder {held_by}"))?;
            let asked = at.parse::<Timestamp>();
            let lift = WaLift {
                jid_hash,
                by,
                tail,
                name,
                gone,
                at,
            };
            match asked {
                Ok(asked) if asked >= since => lifts.push(lift),
                _ => stale.push(lift),
            }
        }
        if !stale.is_empty() {
            self.wa_answer_lift(&stale, false)?;
        }
        Ok(lifts)
    }

    /// The person's answer about `lifts`. A yes ends those holds; the past does not come back.
    /// What was asked at the same moment as one of them is answered with it: the other address of
    /// a person, learned since the window went up.
    pub fn wa_answer_lift(&self, lifts: &[WaLift], yes: bool) -> anyhow::Result<()> {
        let sql = if yes {
            "DELETE FROM wa_holds WHERE held_by = ?2 AND lift_at IS NOT NULL
             AND (jid_hash = ?1 OR lift_at = ?3)"
        } else {
            "UPDATE wa_holds SET lift_at = NULL, lift_tail = NULL
             WHERE held_by = ?2 AND (jid_hash = ?1 OR lift_at = ?3)"
        };
        self.wa_write(|tx| {
            for lift in lifts {
                tx.0.execute(sql, params![lift.jid_hash, lift.by.name(), lift.at])?;
            }
            Ok(())
        })
    }

    /// The day notes of the vault `vault` with held words that brain may still own.
    pub fn wa_days_to_judge(&self, vault: &str) -> anyhow::Result<Vec<WaDay>> {
        let seen = found("n");
        let mut st = self.conn.prepare(&format!(
            "SELECT d.rowid, d.note_path, d.wrote_hash, EXISTS(
                 SELECT 1 FROM history h JOIN notes n ON n.id = h.note
                     JOIN sources s ON s.id = n.source
                 WHERE h.old_path = d.note_path AND s.vault = c.vault AND {seen}),
                 d.removing, d.claim_hash
             FROM wa_days d JOIN wa_chats c ON c.id = d.chat
             WHERE c.vault = ?1 AND d.held_words = 1 AND d.stopped = 0"
        ))?;
        let rows = st.query_map([vault], |r| {
            Ok(WaDay {
                id: r.get(0)?,
                path: r.get(1)?,
                left: WaLeft {
                    wrote: r.get(2)?,
                    claim: r.get(5)?,
                },
                moved: r.get(3)?,
                removing: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Says that brain is deleting the file of the day `day`, before it does, so that a death
    /// between the two leaves it known whose deleting it was; or takes that back.
    pub fn wa_day_removing(&self, day: i64, removing: bool) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_days SET removing = ?2 WHERE rowid = ?1",
                params![day, removing],
            )?;
            Ok(())
        })
    }

    /// For a day of `wa_days_to_judge` whose file brain has just deleted as its own: queues what
    /// is still owed of it, and forgets the day so that it is written again from what is left.
    pub fn wa_day_removed(&self, day: i64, now: Timestamp) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "INSERT INTO wa_purge(vault, path, queued_at, removed)
                 SELECT c.vault, under || d.note_path, ?2, under = ''
                 FROM (SELECT '' AS under UNION ALL SELECT ?3),
                     wa_days d JOIN wa_chats c ON c.id = d.chat
                 WHERE d.rowid = ?1",
                params![day, now.to_string(), archived()],
            )?;
            tx.0.execute("DELETE FROM wa_days WHERE rowid = ?1", [day])?;
            Ok(())
        })
    }

    /// For a day of `wa_days_to_judge` that brain was about to write and never did: there is
    /// nothing to judge, so its record goes and the day is written from what is left.
    pub fn wa_day_unwritten(&self, day: i64) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute("DELETE FROM wa_days WHERE rowid = ?1", [day])?;
            Ok(())
        })
    }

    /// For a day of `wa_days_to_judge` that is the person's now: it keeps its file, and brain
    /// writes it no more.
    pub fn wa_day_stop(&self, day: i64) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute("UPDATE wa_days SET stopped = 1 WHERE rowid = ?1", [day])?;
            Ok(())
        })
    }

    /// The days of the vault `vault`, in chats nobody holds, of which `which` is true.
    fn wa_days_that(&self, vault: &str, which: &str) -> anyhow::Result<Vec<WaStopped>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT DISTINCT c.id, c.name, c.is_group, d.day, d.resume_failed
             FROM wa_days d JOIN wa_chats c ON c.id = d.chat
             WHERE c.vault = ?1 AND ({which}) AND NOT EXISTS(
                 SELECT 1 FROM wa_holds h WHERE h.jid_hash = c.jid_hash)
             ORDER BY c.name, c.id, d.day"
        ))?;
        let rows = st.query_map([vault], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, String>(3)?,
                r.get(4)?,
            ))
        })?;
        rows.map(|row| {
            let (chat, name, group, day, resume_failed) = row?;
            Ok(WaStopped {
                chat,
                name,
                group,
                day: day.parse()?,
                resume_failed,
            })
        })
        .collect()
    }

    /// The days that can be asked to be written again: stopped, or with held words.
    pub fn wa_resumable(&self, vault: &str) -> anyhow::Result<Vec<WaStopped>> {
        self.wa_days_that(vault, "d.stopped = 1 OR d.held_words = 1")
    }

    /// The days stopped, or not written again when asked, and not told of yet, which are told of
    /// by this.
    pub fn wa_tell_stopped(&self, vault: &str) -> anyhow::Result<Vec<WaStopped>> {
        self.wa_write(|tx| {
            let days = self.wa_days_that(
                vault,
                "(d.stopped = 1 OR d.resume_failed = 1) AND d.stop_told = 0",
            )?;
            for day in &days {
                tx.0.execute(
                    "UPDATE wa_days SET stop_told = 1 WHERE chat = ?1 AND day = ?2",
                    params![day.chat, day.day.to_string()],
                )?;
            }
            Ok(days)
        })
    }

    /// Asks the daemon to write a day again.
    pub fn wa_ask_resume(&self, chat: i64, day: Date) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_days SET resume_asked = 1 WHERE chat = ?1 AND day = ?2",
                params![chat, day.to_string()],
            )?;
            Ok(())
        })
    }

    /// The days of the vault `vault` asked to be written again.
    pub fn wa_resumes(&self, vault: &str) -> anyhow::Result<Vec<(i64, Date)>> {
        let days = self.wa_days_that(vault, "d.resume_asked = 1")?;
        Ok(days.into_iter().map(|d| (d.chat, d.day)).collect())
    }

    /// How many notes there are that brain keeps out and does not own, with held words in them.
    /// One that is still to be deleted is not among them.
    pub fn wa_days_kept(&self) -> anyhow::Result<u32> {
        let (seen, queued) = (found("n"), at_or_under("n.path", "q.path"));
        Ok(self.conn.query_row(
            &format!(
                "SELECT count(*) FROM notes n JOIN sources s ON s.id = n.source
                 WHERE {seen} AND n.id IN (
                     SELECT note FROM wa_kept
                     UNION ALL
                     SELECT p.note FROM wa_days d JOIN wa_chats c ON c.id = d.chat
                         JOIN {PATHS} p ON p.path = d.note_path AND p.vault = c.vault
                     WHERE d.held_words = 1 AND d.stopped = 1)
                 AND NOT EXISTS (
                     SELECT 1 FROM wa_purge q WHERE q.vault = s.vault AND {queued})"
            ),
            [],
            |r| r.get(0),
        )?)
    }

    /// The day notes of the vault `vault` that had words since taken back, each by its mark and
    /// its path, whose words the index and the traces may still have: those written again since,
    /// and those brain does not write, until they are purged once.
    pub fn wa_withdrawn(&self, vault: &str) -> anyhow::Result<Vec<(i64, String)>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT w.id, w.path FROM wa_withdrawn w JOIN wa_chats c ON c.id = w.chat
             WHERE c.vault = ?1 AND iif({LEFT_ALONE}, NOT w.purged, NOT EXISTS(
                 SELECT 1 FROM wa_stale s WHERE s.chat = w.chat AND s.day = w.day))"
        ))?;
        let rows = st.query_map([vault], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The index and the traces have nothing more of what the `marks` of `wa_withdrawn` stood
    /// for. A mark replaced since it was listed is not among them. A day to be written again
    /// keeps its mark, to be purged once written. One brain does not write keeps it too, as
    /// purged: `status` counts it, and it is purged again if brain writes it after all.
    pub fn wa_forgot_withdrawn(&self, marks: &[(i64, String)]) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for (mark, _) in marks {
                tx.0.execute(
                    &format!(
                        "DELETE FROM wa_withdrawn AS w
                         WHERE id = ?1 AND NOT {LEFT_ALONE} AND NOT EXISTS(
                             SELECT 1 FROM wa_stale s WHERE s.chat = w.chat AND s.day = w.day)"
                    ),
                    [mark],
                )?;
                tx.0.execute(
                    &format!(
                        "UPDATE wa_withdrawn AS w SET purged = 1 WHERE id = ?1 AND {LEFT_ALONE}"
                    ),
                    [mark],
                )?;
            }
            Ok(())
        })
    }

    /// How many days of the vault `vault`, in chats nobody holds, have a note brain no longer
    /// writes that may still have words their sender has since edited or deleted.
    pub fn wa_days_still_saying(&self, vault: &str) -> anyhow::Result<u32> {
        let seen = found("n");
        Ok(self.conn.query_row(
            &format!(
                "SELECT count(*) FROM (
                     SELECT DISTINCT w.chat, w.day FROM wa_withdrawn w
                     JOIN wa_chats c ON c.id = w.chat
                     JOIN wa_days d ON d.chat = w.chat AND d.day = w.day AND d.note_path = w.path
                     JOIN {PATHS} p ON p.path = w.path AND p.vault = c.vault
                     JOIN notes n ON n.id = p.note
                     WHERE c.vault = ?1 AND d.stopped = 1 AND {seen} AND NOT EXISTS(
                         SELECT 1 FROM wa_holds h WHERE h.jid_hash = c.jid_hash))"
            ),
            [vault],
            |r| r.get(0),
        )?)
    }

    /// Drops the edits set aside more than `PARKED_FOR` before `now`, whose message never came.
    pub fn wa_expire_pending(&self, now: Timestamp) -> anyhow::Result<()> {
        let before = (now - PARKED_FOR).as_second();
        // Asked first, so that a look with nothing to drop writes nothing.
        let any: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM wa_pending WHERE parked_at < ?1)",
            [before],
            |r| r.get(0),
        )?;
        if any {
            self.wa_destroy(|tx| {
                tx.0.execute("DELETE FROM wa_pending WHERE parked_at < ?1", [before])?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// The files of the vault `vault` that a hold queued for deleting, each with the id of its
    /// place in the queue and whether the file is deleted already.
    pub fn wa_purges(&self, vault: &str) -> anyhow::Result<Vec<(i64, String, bool)>> {
        let mut st = self
            .conn
            .prepare("SELECT id, path, removed FROM wa_purge WHERE vault = ?1 ORDER BY id")?;
        let rows = st.query_map([vault], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn wa_purged(&self, ids: &[i64]) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for id in ids {
                tx.0.execute("DELETE FROM wa_purge WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// The words a hold or a delete for everyone took, each with its place in the queue, which the
    /// daemon takes out of what past AI sessions quoted.
    pub fn wa_quoted(&self) -> anyhow::Result<Vec<(i64, String)>> {
        let mut st = self
            .conn
            .prepare("SELECT id, words FROM wa_quoted ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn wa_quoted_done(&self, ids: &[i64]) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for id in ids {
                tx.0.execute("DELETE FROM wa_quoted WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// The folders of the vault `vault` that a hold queued for removing once nothing is left in
    /// them, each with the id of its place in the queue.
    pub fn wa_purge_dirs(&self, vault: &str) -> anyhow::Result<Vec<(i64, String)>> {
        let mut st = self
            .conn
            .prepare("SELECT id, path FROM wa_purge_dirs WHERE vault = ?1 ORDER BY id")?;
        let rows = st.query_map([vault], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Takes the folders of `wa_purge_dirs` that are dealt with off the queue.
    pub fn wa_purged_dirs(&self, done: &[i64]) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for id in done {
                tx.0.execute("DELETE FROM wa_purge_dirs WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// The folders on record of the held chats of the vault `vault` that a gone folder may leave
    /// the record of, each with its name on record and its path in the vault: not those of a chat
    /// whose delete still waits for a yes, which queues the folder's place in the archive from
    /// the record.
    pub fn wa_held_folders(&self, vault: &str) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT DISTINCT f.dir, {FOLDER}
             FROM wa_holds o JOIN wa_folders f ON f.jid_hash = o.jid_hash
                 JOIN vaults v ON v.id = f.vault
             WHERE f.vault = ?1 AND {FOLDER} IS NOT NULL AND NOT EXISTS(
                 SELECT 1 FROM wa_holds w WHERE w.jid_hash = f.jid_hash AND w.delete_pending = 1)"
        ))?;
        let rows = st.query_map([vault], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drops the folders `dirs` of the vault `vault` from the record, a held chat's whose folder is
    /// gone: the name of a folder is the chat's, and none outlives it.
    pub fn wa_folders_gone(&self, vault: &str, dirs: &[String]) -> anyhow::Result<()> {
        self.wa_destroy(|tx| {
            for dir in dirs {
                tx.0.execute(
                    "DELETE FROM wa_folders WHERE vault = ?1 AND dir = ?2",
                    params![vault, dir],
                )?;
            }
            Ok(())
        })
    }

    /// Deletes the session and what belongs to one connection of it, and marks the account
    /// unlinked. Chats, lines and holds stay.
    pub fn wa_forget(&self) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute_batch(&format!(
                "DELETE FROM wa_session;
                 DELETE FROM wa_pending_lids;
                 DELETE FROM wa_backoff;
                 UPDATE wa_lines SET {UNHEARD} WHERE voice = 'pending';
                 UPDATE wa_account SET state = 'unlinked', number_tail = NULL,
                     ban_code = NULL, ban_until = NULL;"
            ))?;
            Ok(())
        })?;
        self.wa_empty_log()
    }

    /// Keeps what a person is to be told of the link, or that there is nothing. What is already
    /// kept is not told again.
    pub fn wa_say(&self, what: &str) -> anyhow::Result<()> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if self.wa_said()?.unwrap_or_default() != what {
            self.set_meta(SAID, what)?;
            tx.execute("UPDATE wa_account SET told = 0", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// What there is to say of the link.
    pub fn wa_said(&self) -> anyhow::Result<Option<String>> {
        Ok(self.meta(SAID)?.filter(|said| !said.is_empty()))
    }

    /// `wa_said`, the first time it is asked for only.
    pub fn wa_tell(&self) -> anyhow::Result<Option<String>> {
        let Some(said) = self.wa_said()? else {
            return Ok(None);
        };
        let untold = self
            .conn
            .execute("UPDATE wa_account SET told = 1 WHERE told = 0", [])?;
        Ok((untold == 1).then_some(said))
    }

    pub fn wa_set_state(&self, state: WaState) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute("UPDATE wa_account SET state = ?1", [state.name()])?;
            Ok(())
        })
    }

    /// Records a temporary ban's code and end, or that there is none.
    pub fn wa_set_ban(&self, ban: Option<(i32, Timestamp)>) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "UPDATE wa_account SET ban_code = ?1, ban_until = ?2",
                params![ban.map(|b| b.0), ban.map(|b| b.1.to_string())],
            )?;
            Ok(())
        })
    }

    /// How many connections were tried since one last stayed up.
    pub fn wa_backoff(&self) -> anyhow::Result<u32> {
        let attempt = self
            .conn
            .query_row("SELECT attempt FROM wa_backoff", [], |r| r.get(0))
            .optional()?;
        Ok(attempt.unwrap_or(0))
    }

    pub fn wa_set_backoff(&self, attempt: u32) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            tx.0.execute(
                "INSERT INTO wa_backoff(id, attempt) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET attempt = excluded.attempt",
                [attempt],
            )?;
            Ok(())
        })
    }

    /// How many messages could not be decrypted and have not come again, in chats nobody holds.
    pub fn wa_unreadable(&self) -> anyhow::Result<u32> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM wa_lines l JOIN wa_chats c ON c.id = l.chat
             WHERE l.kind = ?1 AND NOT EXISTS(
                 SELECT 1 FROM wa_holds h WHERE h.jid_hash = c.jid_hash)",
            [UNREADABLE],
            |r| r.get(0),
        )?)
    }

    /// Whether no session is stored, so there is nothing to connect with.
    pub fn wa_session_empty(&self) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT NOT EXISTS(SELECT 1 FROM wa_session)", [], |r| {
                r.get(0)
            })?)
    }

    pub fn wa_lids_tried(&self, lid_hashes: &[Vec<u8>]) -> anyhow::Result<()> {
        self.wa_write(|tx| {
            for hash in lid_hashes {
                tx.0.execute(
                    "UPDATE wa_pending_lids SET tries = tries + 1 WHERE lid_hash = ?1",
                    [hash],
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::StatementStatus;

    use super::*;
    use crate::db::{self, Durability};
    use crate::files;

    /// An index whose store holds one chat with a day and, for each of `others`, a note, and a
    /// chat that no hold is of with a day and a line of history.
    fn held_among(others: u32) -> (tempfile::TempDir, Index) {
        let data = tempfile::tempdir().unwrap();
        let at = data.path().join(files::STORE);
        let store = db::open(&at, crate::store::MIGRATIONS, Durability::Normal).unwrap();
        let index = data.path().join(files::INDEX);
        drop(db::open(&index, db::INDEX_MIGRATIONS, Durability::Normal).unwrap());
        store
            .execute_batch(&format!(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0);
                 INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                     VALUES (1, 'v', X'01', 'A', 0);
                 INSERT INTO wa_folders(vault, dir, jid_hash) VALUES ('v', 'a', X'01');
                 INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'01', 'person');
                 WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i <= {others})
                 INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                     SELECT i, 'v', CAST('h' || i AS BLOB), 'C', 0 FROM n;
                 INSERT INTO wa_folders(vault, dir, jid_hash)
                     SELECT 'v', 'c' || id, jid_hash FROM wa_chats WHERE id > 1;
                 INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
                     SELECT c.id, '2026-12-04', 1, 'inbox/whatsapp/' || f.dir || '/d.md', X'00',
                         'x'
                     FROM wa_chats c JOIN wa_folders f ON f.jid_hash = c.jid_hash;
                 INSERT INTO history(note, at, what, old_path, new_path, who)
                     SELECT 'r' || id, 'x', 'moved', 'old/' || id, 'new/' || id, 'pass'
                     FROM wa_chats WHERE id > 1;"
            ))
            .unwrap();
        let idx = Index::open(data.path()).unwrap();
        idx.conn
            .execute_batch(&format!(
                "INSERT INTO main.meta(key, value) VALUES ('vault', 'v');
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i <= {others})
                 INSERT INTO main.notes(note, path, hash, size, mtime_ns, title, tags, kind, place,
                         disclosure, text_hash)
                     SELECT 'r' || i, 'n' || i || '.md', X'00', 0, 0, '', '', 'knowledge',
                         'kept', 'private', X'00' FROM n;"
            ))
            .unwrap();
        (data, idx)
    }

    /// The steps SQLite takes to read the one note at `n1.md` through `readable`.
    fn steps_to_read_one(idx: &Index) -> i32 {
        let mut st = idx
            .conn
            .prepare("SELECT path FROM readable WHERE path = 'n1.md'")
            .unwrap();
        let found: Vec<String> = st
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(found, ["n1.md"]);
        st.get_status(StatementStatus::VmStep)
    }

    /// Reading a note costs what is held, not what brain has of the chats that are not. SQLite's
    /// count of its steps stands in for the time, which no test reads.
    #[test]
    fn a_note_is_read_in_as_many_steps_however_much_no_hold_is_of() {
        let (_few, few) = held_among(5);
        let (_many, many) = held_among(500);
        assert_eq!(steps_to_read_one(&many), steps_to_read_one(&few));
    }

    /// `watch` names the columns whose change writes a day again. One added to the table and left
    /// out there would never reach a note.
    #[test]
    fn a_change_to_any_column_a_note_could_show_marks_its_day() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("t.db");
        let conn = db::open(&path, crate::store::MIGRATIONS, Durability::Normal).unwrap();
        watch(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('v', '/v', 'inbox', 0);
             INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 VALUES (1, 'v', X'01', 'A', 0);
             INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
                 VALUES (1, X'02', 'M', 0, '2026-12-04', 'text');",
        )
        .unwrap();
        // Only the hearing of voice notes reads these.
        let unshown = ["voice", "media_ref", "voice_tries", "voice_after"];
        let mut st = conn
            .prepare("SELECT name FROM pragma_table_info('wa_lines')")
            .unwrap();
        let columns = st.query_map([], |r| r.get::<_, String>(0)).unwrap();
        for column in columns.map(Result::unwrap) {
            conn.execute("DELETE FROM wa_stale", []).unwrap();
            let unchanged = format!("UPDATE wa_lines SET {column} = {column}");
            assert_eq!(conn.execute(&unchanged, []).unwrap(), 1);
            let marked: bool = conn
                .query_row("SELECT EXISTS(SELECT 1 FROM wa_stale)", [], |r| r.get(0))
                .unwrap();
            assert_eq!(marked, !unshown.contains(&column.as_str()), "{column}");
        }
    }
}
