//! The daemon's hold on the WhatsApp link, which is served on a thread of its own, and what the
//! doors ask of it. A door grants nothing that widens what brain reads: it leaves a request in the
//! store, and a window asks for the person's yes. Keeping a chat out only narrows it, so a door
//! writes that straight to the store. Dropping the hold stops the service and waits for it, only
//! so long, so there is never a second connection and a stuck client never holds the daemon.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use brain_index::Index;
use brain_index::store::{Kept, Store};
use brain_index::whatsapp::{WAIT, WaChat, WaRequest, WaState, WaStopped};
use brain_note::Vault;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{is_folder, remove_empty_within, remove_plain_within, remove_within};
use brain_whatsapp::hold::{self, ChatRef, Delete, Held, HeldBy, HoldOutcome, Meant, Unheld};
use brain_whatsapp::{Stop, live_keychain, quoted};
use jiff::Timestamp;
use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::daemon::{self, must_be_running};
use crate::out::terminal;
use crate::{extension, meetings, sessions};

mod render;

pub use render::FOLDER;
use render::Renderer;

/// The longest a drop waits for the service to end: past a store write that waits its whole time
/// for another writer.
const PATIENCE: Duration = WAIT.saturating_add(Duration::from_secs(10));

/// What a person, or their AI tool, can ask of the link.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Link,
    Status,
    Unlink,
    Resume,
    Hold,
    Unhold,
}

/// The chat a door names, and who is holding it: the company's records name theirs by number.
pub type Named = (ChatRef, HeldBy);

/// Does what was asked and says what came of it. `day` is the day to resume. `delete` is when what brain has of a chat being
/// held goes: the person's own command at once, an AI tool's after their yes in a window.
pub fn act(
    dirs: &Dirs,
    action: Action,
    chat: Option<Named>,
    day: Option<Date>,
    delete: Delete,
    now: Timestamp,
) -> anyhow::Result<String> {
    let config = Config::load(dirs)?;
    let named = matches!(action, Action::Hold | Action::Unhold | Action::Resume);
    ensure!(
        named || chat.is_none(),
        "only hold, unhold and resume take a chat"
    );
    ensure!(
        matches!(action, Action::Resume) || day.is_none(),
        "only resume takes a day"
    );
    let which = "say which chat: its name, or its number with + and the country code";
    match action {
        Action::Hold => {
            let (chat, by) = chat.context(which)?;
            keep_out(dirs, &chat, Held { by, delete }, now)
        }
        Action::Unhold => {
            let (chat, by) = chat.context(which)?;
            read_again(dirs, &chat, by, now)
        }
        Action::Link => request_link(dirs, &Vault::open(&config.vault)?, now),
        Action::Status => {
            Ok(status(dirs, now)?.unwrap_or_else(|| "WhatsApp: not linked".to_string()))
        }
        Action::Unlink => unlink(dirs, now),
        Action::Resume => resume(dirs, chat.map(|(chat, _)| chat), day),
    }
}

/// Holds `chat` and says what comes of what brain already has of it.
fn keep_out(dirs: &Dirs, chat: &ChatRef, held: Held, now: Timestamp) -> anyhow::Result<String> {
    let store = Store::open(&dirs.data)?;
    let done = hold::set(store, &*live_keychain(), chat, held, now)?;
    let running = daemon::running(dirs);
    let later = if running {
        ""
    } else {
        " once brain is running"
    };
    let files = if running {
        ""
    } else {
        "; its files, and what your past AI sessions quoted of it, go once brain is running"
    };
    Ok(match done {
        HoldOutcome::Held { waits: true } => format!(
            "brain records nothing more from that chat. A window on your screen asks{later} \
             whether to delete what brain already has of it"
        ),
        HoldOutcome::Held { waits: false } => format!(
            "brain keeps that chat out: nothing more is recorded, and what brain had of it is \
             deleted{files}. Copies brain made of its own records may still hold it"
        ),
        HoldOutcome::Candidates(chats) => candidates(&chats),
        HoldOutcome::Nothing => "brain knows no chat called that, so nothing is held. To keep \
             out a chat it has not seen, give its number with + and the country code"
            .to_string(),
    })
}

/// Asks the daemon to ask the person whether to read `chat` again.
fn read_again(dirs: &Dirs, chat: &ChatRef, by: HeldBy, now: Timestamp) -> anyhow::Result<String> {
    ensure!(
        dialog::supported(),
        "windows are macOS only at first, so a held chat cannot be read again here yet"
    );
    must_be_running(dirs)?;
    let store = Store::open(&dirs.data)?;
    Ok(
        match hold::unhold(store, &*live_keychain(), chat, by, now)? {
            Unheld::Asked => {
                "brain is asking on your screen; the chat stays out unless you say yes"
            }
            Unheld::NotHeld { by_another: false } => "that chat is not held",
            Unheld::NotHeld { by_another: true } if by == HeldBy::Person => {
                "that chat is not held by you; it is held for your company's records"
            }
            Unheld::NotHeld { by_another: true } => {
                "that chat is not held for your company's records; you hold it yourself"
            }
            Unheld::Candidates(chats) => return Ok(candidates(&chats)),
            Unheld::Nothing => {
                "brain keeps no chat out under that name. Give the whole name as it was, or the \
             number with + and the country code"
            }
        }
        .to_string(),
    )
}

/// Asks the daemon to write again a day brain had stopped writing. Nothing of the person's is
/// lost by it, so no window asks.
fn resume(dirs: &Dirs, chat: Option<ChatRef>, day: Option<Date>) -> anyhow::Result<String> {
    let nothing = || "no chat day is stopped, so there is nothing to resume".to_string();
    let store = Store::open(&dirs.data)?;
    let Some(account) = store.wa_account()? else {
        return Ok(nothing());
    };
    let days = store.wa_resumable(&account.vault)?;
    if days.is_empty() {
        return Ok(nothing());
    }
    let listed = |days: &[WaStopped]| -> String {
        days.iter()
            .map(|d| format!("\n{} {}", quoted(&d.name, d.group), d.day))
            .collect()
    };
    let (Some(chat), Some(day)) = (chat, day) else {
        return Ok(format!(
            "say which chat and which day to write again, of these:{}",
            listed(&days)
        ));
    };
    let chats = match hold::meant(&store, &*live_keychain(), &chat)? {
        Meant::Chats(chats) => chats,
        Meant::Candidates(chats) => {
            return Ok(format!(
                "more than one chat could be meant. Say which, by its full name or its # in this \
                 list:{}",
                numbered(&chats)
            ));
        }
    };
    let Some(wanted) = days
        .iter()
        .find(|d| d.day == day && chats.contains(&d.chat))
    else {
        return Ok(format!(
            "that chat's note for that day is not one brain stopped writing. These are:{}",
            listed(&days)
        ));
    };
    let writable = store.wa_read(|tx| {
        Ok(!tx.shown_lines(wanted.chat, day)?.is_empty()
            || tx.day_parts(wanted.chat, day)?.iter().any(|p| p.held_words))
    })?;
    if !writable {
        return Ok(
            "brain no longer has the lines of that day, so it cannot write it again; the note \
             stays as it is"
                .to_string(),
        );
    }
    must_be_running(dirs)?;
    store.wa_ask_resume(wanted.chat, day)?;
    Ok(
        "brain is writing that day again; what stands in its place is moved to the archive first"
            .to_string(),
    )
}

/// The chats of `chats`, each with the `#` that names it.
fn numbered(chats: &[WaChat]) -> String {
    chats
        .iter()
        .map(|chat| format!("\n#{} {}", chat.id, quoted(&chat.name, chat.group)))
        .collect()
}

/// The chats a name could mean.
fn candidates(chats: &[WaChat]) -> String {
    format!(
        "nothing is held yet: more than one chat could be meant, or only part of a name was \
         given. Say which, by its full name or its # in this list:{}",
        numbered(chats)
    )
}

/// Deletes what holds queued for the notes folder `vault`: the files, then what brain keeps of
/// them in the index and its log, in the traces, and their paths in its history, then the
/// folders that nothing is left in. A folder with a file of the person's in it stays. A day note
/// with held words goes first, if it is still as brain wrote it. What could not be deleted is
/// tried again.
pub fn purge(
    dirs: &Dirs,
    store: &Store,
    vault: &Vault,
    idx: &mut Index,
    now: Timestamp,
) -> anyhow::Result<()> {
    // Not a folder a vault only left: that one is the person's own again.
    let Some(id) = store.vault_here(&vault.root)? else {
        return Ok(());
    };
    let days = store.wa_days_to_judge(&id)?;
    let folders = store.wa_purge_dirs(&id)?;
    if days.is_empty() && folders.is_empty() && store.wa_purges(&id)?.is_empty() {
        return Ok(());
    }
    // A folder that is away has its files still, wherever it is.
    ensure!(
        is_folder(&vault.root),
        "a held chat's files wait for your notes folder to be back"
    );
    let mut failed = false;
    for day in days {
        let path = Path::new(&day.path);
        match std::fs::read(vault.root.join(path)) {
            // Compared as it is deleted: what was written to it since is not brain's to delete.
            Ok(file) if day.left.is(&Sha256::digest(&file)) => {
                store.wa_day_removing(day.id, true)?;
                match remove_within(&vault.root, path) {
                    Ok(()) => store.wa_day_removed(day.id, now)?,
                    Err(_) => {
                        // The file is there still: gone later, it was not brain that took it.
                        store.wa_day_removing(day.id, false)?;
                        failed = true;
                    }
                }
            }
            Ok(_) => store.wa_day_stop(day.id)?,
            // Seen elsewhere, it was moved, which makes it theirs.
            Err(e) if e.kind() == ErrorKind::NotFound && day.moved => store.wa_day_stop(day.id)?,
            // With no folder of chats either, it may be an empty stand-in for the person's, and
            // what brain had said it would do settles nothing. brain makes that folder first.
            Err(e)
                if e.kind() == ErrorKind::NotFound
                    && !chats_folder_stands(&vault.root, path.ancestors().nth(2)) => {}
            // brain was deleting it, and did.
            Err(e) if e.kind() == ErrorKind::NotFound && (day.removing || day.left.removes()) => {
                store.wa_day_removed(day.id, now)?;
            }
            // brain was about to write the first file there and never did.
            Err(e) if e.kind() == ErrorKind::NotFound && day.left.unwritten() => {
                store.wa_day_unwritten(day.id)?;
            }
            // Otherwise a file that is not there settles nothing, since the folder may be an
            // empty stand-in for the person's.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => failed = true,
        }
    }
    let queued = store.wa_purges(&id)?;
    let all: Vec<String> = queued.iter().map(|(_, path, _)| path.clone()).collect();
    let notes = store.notes_under(&id, &all)?;
    let (mut done, mut gone) = (Vec::new(), Vec::new());
    for (at, path, removed) in queued {
        let gone_now = match removed {
            true => Ok(()),
            false => remove_plain_within(&vault.root, Path::new(&path)),
        };
        match gone_now {
            Ok(()) => {
                done.push(at);
                gone.push(path);
            }
            Err(_) => failed = true,
        }
    }
    if !done.is_empty() {
        idx.reindex(vault, now)?;
        ensure!(
            daemon::purge(dirs, notes.iter().map(ToString::to_string)),
            "a held chat is purged from the traces next time"
        );
        store.hash_paths_under(&id, &gone)?;
        idx.forget_deleted()?;
        store.wa_purged(&done)?;
    }
    // A folder is only empty once its files are gone, so none is tried while one is owed.
    if !failed {
        let mut done = Vec::new();
        for (at, path) in folders {
            match remove_empty_within(&vault.root, Path::new(&path)) {
                Ok(()) => done.push(at),
                Err(_) => failed = true,
            }
        }
        store.wa_purged_dirs(&done)?;
    }
    // No path and no name: this goes to the daemon's log.
    ensure!(
        !failed,
        "brain could not delete some of a held chat's files, perhaps behind a link; it tries again"
    );
    Ok(())
}

/// What the daemon keeps between its looks: one connection to the store, which the first look
/// opens, and the renderer's pace.
#[derive(Default)]
pub struct Tending {
    store: Option<Kept>,
    renderer: Renderer,
}

/// What the daemon does for the chats of `vault` at each look: drops the edits that waited too
/// long, takes back on record the chat folders it has lost, deletes what holds queued, writes again the days asked for, then the days whose rows
/// changed, and then takes what their senders took back out of what else has it, past AI
/// sessions included.
pub fn tend(
    dirs: &Dirs,
    vault: &Vault,
    idx: &mut Index,
    kept: &mut Tending,
    now: Timestamp,
) -> anyhow::Result<()> {
    let store = match &mut kept.store {
        Some(store) => store,
        none => none.insert(Kept::new(Store::open(&dirs.data)?)),
    }
    .look()?;
    let expired = store.wa_expire_pending(now);
    let found = render::recognise(store, vault).map_err(render::unnamed);
    let purged = purge(dirs, store, vault, idx, now);
    let resumed = resume_asked(store, vault, idx, now);
    let written = kept.renderer.turn(store, vault, now);
    let gone = forget_gone_folders(store, vault);
    let forgotten = forget_withdrawn(dirs, store, vault, idx, now);
    let quoted = forget_quoted(dirs, store, now);
    // Each failure is said: one that stays, as an unread mark does, hides no other.
    let failed: Vec<String> = [
        expired, found, purged, resumed, written, gone, forgotten, quoted,
    ]
    .into_iter()
    .filter_map(Result::err)
    .map(|e| format!("{e:#}"))
    .collect();
    ensure!(failed.is_empty(), "{}", failed.join("\nwhatsapp: "));
    Ok(())
}

/// Whether the folder of chats `chats`, relative to the notes folder `root`, is there. Where it
/// is not, an empty stand-in for the person's notes folder (an unmounted drive's mount point)
/// looks as the real one does with nothing of brain's in it, and a missing file or folder settles
/// nothing.
fn chats_folder_stands(root: &Path, chats: Option<&Path>) -> bool {
    chats.is_some_and(|chats| is_folder(&root.join(chats)))
}

/// Drops from the record the folder of each held chat that is gone, a folder that stood on after a
/// hold, for a file of the person's, included: its name is the chat's, and none outlives it. A
/// folder whose chat's delete still waits for a yes stays on record for the yes, which queues its
/// place in the archive from it.
fn forget_gone_folders(store: &Store, vault: &Vault) -> anyhow::Result<()> {
    let Some(id) = store.vault_here(&vault.root)? else {
        return Ok(());
    };
    let (mut gone, mut failed) = (Vec::new(), false);
    for (dir, path) in store.wa_held_folders(&id)? {
        if !chats_folder_stands(&vault.root, Path::new(&path).parent()) {
            continue;
        }
        match std::fs::symlink_metadata(vault.root.join(path)) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => gone.push(dir),
            Err(e) if e.kind() == ErrorKind::NotFound => gone.push(dir),
            Err(_) => failed = true,
        }
    }
    // Each look comes here, and a deleting transaction empties the log.
    if !gone.is_empty() {
        store.wa_folders_gone(&id, &gone)?;
    }
    // No path and no name: this goes to the daemon's log.
    ensure!(
        !failed,
        "brain could not look for the folder of a held chat; it tries again"
    );
    Ok(())
}

/// Takes out of the index and the traces what is left there of words that were edited or
/// deleted, once the day's note is written without them.
fn forget_withdrawn(
    dirs: &Dirs,
    store: &Store,
    vault: &Vault,
    idx: &mut Index,
    now: Timestamp,
) -> anyhow::Result<()> {
    // A folder that is away has its files still.
    if !is_folder(&vault.root) {
        return Ok(());
    }
    let Some(id) = store.vault_here(&vault.root)? else {
        return Ok(());
    };
    let days = store.wa_withdrawn(&id)?;
    if days.is_empty() {
        return Ok(());
    }
    idx.reindex(vault, now)?;
    let paths: Vec<String> = days.iter().map(|(.., path)| path.clone()).collect();
    let notes = store.notes_under(&id, &paths)?;
    ensure!(
        daemon::purge(dirs, notes.iter().map(ToString::to_string)),
        "words taken back are purged from the traces next time"
    );
    idx.forget_deleted()?;
    store.wa_forgot_withdrawn(&days)
}

/// Takes out of what brain kept of past AI sessions what quoted the words a hold or a delete for
/// everyone took, and then the words themselves, once nothing more is owed to the sessions.
fn forget_quoted(dirs: &Dirs, store: &Store, now: Timestamp) -> anyhow::Result<()> {
    let owed = store.wa_quoted()?;
    if owed.is_empty() {
        return Ok(());
    }
    let words: Vec<String> = owed.iter().map(|(_, words)| words.clone()).collect();
    if sessions::forget_quoted(
        dirs,
        &sessions::projects()?,
        now,
        sessions::BATCH_BYTES,
        &words,
    )? {
        let ids: Vec<i64> = owed.iter().map(|(id, _)| *id).collect();
        store.wa_quoted_done(&ids)?;
    }
    Ok(())
}

/// Writes again the days asked for.
fn resume_asked(
    store: &Store,
    vault: &Vault,
    idx: &mut Index,
    now: Timestamp,
) -> anyhow::Result<()> {
    if !is_folder(&vault.root) {
        return Ok(());
    }
    let Some(id) = store.vault_here(&vault.root)? else {
        return Ok(());
    };
    for (chat, day) in store.wa_resumes(&id)? {
        render::resume(store, vault, idx, chat, day, now).map_err(render::unnamed)?;
    }
    Ok(())
}

/// Asks the daemon to link, for the notes folder `vault`.
fn request_link(dirs: &Dirs, vault: &Vault, now: Timestamp) -> anyhow::Result<String> {
    ensure!(
        dialog::supported(),
        "windows are macOS only at first, so WhatsApp cannot be linked here yet"
    );
    must_be_running(dirs)?;
    let store = Store::open(&dirs.data)?;
    let id = store
        .vault_id(&vault.root)?
        .context("brain has not read your notes folder yet; try again in a moment")?;
    let account = store.wa_account()?;
    // A new request takes the older one's place, and an unlink must not be lost, nor the window
    // that asks what it leaves.
    ensure!(
        account
            .as_ref()
            .is_none_or(|a| !matches!(a.request, Some(WaRequest::Unlink | WaRequest::Erase))),
        "brain is still unlinking WhatsApp (a window may be waiting for your answer); ask to \
         link again once it has"
    );
    let account = account.filter(|a| a.state != WaState::Unlinked);
    if account.as_ref().is_some_and(|a| a.vault != id) {
        bail!("WhatsApp is linked for another notes folder; unlink it first");
    }
    let linked = account.filter(|a| a.state == WaState::Linked);
    if linked.as_ref().is_some_and(|a| a.reviewed) {
        return Ok("WhatsApp is already linked".to_string());
    }
    store.wa_request(&id, WaRequest::Link, now)?;
    Ok(match linked {
        Some(_) => "brain is opening the window to choose which chats to keep out",
        None => {
            "waiting for the window: brain is asking you on your screen, and nothing is linked \
             until you say yes"
        }
    }
    .to_string())
}

/// Asks the daemon to unlink, which takes the link away. What brain stored of the chats goes only
/// on a yes in a window the daemon then opens, which neither the command nor an AI tool can
/// answer. An account unlinked already, by the person or by the phone, is unlinked again while
/// brain stores anything, to be asked.
fn unlink(dirs: &Dirs, now: Timestamp) -> anyhow::Result<String> {
    let store = Store::open(&dirs.data)?;
    let stored = store.wa_stored()?;
    // An unlinked account with nothing asked of it and nothing stored has nothing to take away.
    let Some(account) = store
        .wa_account()?
        .filter(|a| stored || a.state != WaState::Unlinked || a.request.is_some())
    else {
        return Ok("WhatsApp is not linked".to_string());
    };
    must_be_running(dirs)?;
    store.wa_request(&account.vault, WaRequest::Unlink, now)?;
    Ok(
        "brain is unlinking WhatsApp. If it has stored your chats, a window on your screen then \
        asks whether to delete them: they stay unless you say yes there"
            .to_string(),
    )
}

/// Where the link stands, for a person who has ever asked for one.
pub fn status(dirs: &Dirs, now: Timestamp) -> anyhow::Result<Option<String>> {
    let store = Store::open(&dirs.data)?;
    let Some(account) = store.wa_account()? else {
        return Ok(None);
    };
    let tail = account
        .number_tail
        .map(|tail| format!(" (number ending {tail})"))
        .unwrap_or_default();
    let stands = match (account.request, account.state) {
        (Some(WaRequest::Unlink), _) => "unlinking".to_string(),
        (Some(WaRequest::Erase), _) => "unlinked; waiting for your answer in the window on your \
             screen about deleting what brain stored of your chats"
            .to_string(),
        (_, WaState::Linked) if account.reviewed => format!("linked{tail}"),
        (_, WaState::Linked) => format!(
            "linked{tail}; nothing becomes a note until you choose which chats to keep out: ask \
             to link WhatsApp again to open that window"
        ),
        (Some(WaRequest::Link), _) => {
            "waiting for your answer in the window on your screen".to_string()
        }
        (None, WaState::Linking) => "linking; if a window shows a code, scan it".to_string(),
        (None, WaState::Attention) => "stopped".to_string(),
        (None, WaState::Unlinked) => "not linked".to_string(),
    };
    let mut lines = vec![format!("WhatsApp: {stands}")];
    lines.extend(store.wa_said()?);
    lines.extend(match store.wa_unreadable()? {
        0 => None,
        1 => Some("1 message could not be read".to_string()),
        n => Some(format!("{n} messages could not be read")),
    });
    // A count and no path: an AI tool reads this too, and the files are held out of its answers.
    lines.extend(match store.wa_days_kept()? {
        0 => None,
        1 => Some(
            "brain leaves 1 day note of yours out of its answers: words in it came under a hold"
                .to_string(),
        ),
        n => Some(format!(
            "brain leaves {n} day notes of yours out of its answers: words in them came under a \
             hold"
        )),
    });
    lines.extend(match store.wa_days_still_saying(&account.vault)? {
        0 => None,
        1 => Some(
            "1 day note of yours may still have words their sender has since edited or deleted"
                .to_string(),
        ),
        n => Some(format!(
            "{n} day notes of yours may still have words their senders have since edited or \
             deleted"
        )),
    });
    // Said once each.
    lines.extend(store.wa_tell_stopped(&account.vault)?.iter().map(|d| {
        let (name, day) = (quoted(&d.name, d.group), d.day);
        match d.resume_failed {
            true => format!(
                "brain did not write the note of {name} for {day} again: what is in its place \
                 could not be moved safely to the archive, perhaps because of a link. Put that \
                 right, then ask to resume that day again"
            ),
            false => format!(
                "brain no longer writes the note of {name} for {day}: it is gone, or is not \
                 what brain wrote. Ask to resume that day to have it written again"
            ),
        }
    }));
    lines.extend(
        account
            .ban_until
            .filter(|until| *until > now)
            .map(|until| format!("waiting until {until}, as WhatsApp asked")),
    );
    Ok(Some(lines.join("\n")))
}

/// A line of the daemon's log.
fn said(line: &str) {
    eprintln!("{}", terminal(&format!("whatsapp: {line}")));
}

pub struct Client {
    stop: Stop,
    /// Hangs up when the client's thread ends, a panic included.
    ended: Receiver<()>,
    patience: Duration,
}

impl Drop for Client {
    /// A client can be stuck where no stop reaches it: a Keychain prompt nobody answers, or a
    /// download that stalls. Past the wait its thread is left behind, so `serve` returns. It has
    /// been told to stop, so it dials nothing more; it holds no writer lock; and its store writes
    /// are single transactions, which a process that exits cannot leave half done.
    fn drop(&mut self) {
        self.stop.stop();
        let _ = self.ended.recv_timeout(self.patience);
    }
}

/// Serves the link for the notes folder `vault` until the hold is dropped.
pub fn start(dirs: &Dirs, vault: &Vault) -> Client {
    let (data, root) = (dirs.data.clone(), vault.root.clone());
    // Looked for each time, since it may be installed while the daemon runs.
    let dirs = dirs.clone();
    let meet = move || extension::find(&dirs, meetings::NAME);
    spawn(move |stop| brain_whatsapp::run_live(data, root, stop, said, meet))
}

fn spawn(run: impl FnOnce(Stop) -> anyhow::Result<()> + Send + 'static) -> Client {
    let stop = Stop::default();
    let asked = stop.clone();
    let (running, ended) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _running = running;
        if let Err(e) = run(asked) {
            said(&format!("{e:#}"));
        }
    });
    Client {
        stop,
        ended,
        patience: PATIENCE,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use brain_index::db::{self, Durability};
    use brain_index::files;
    use brain_index::store::MIGRATIONS;
    use brain_index::whatsapp::{DELETED, WaChange, WaLine, WaNamed};
    use brain_platform::fs::{
        Lock, Privacy, create_dir_private, remove, rename_within, write_atomic,
    };
    use jiff::SignedDuration;
    use serde_json::json;

    use super::*;
    use crate::calls;

    #[test]
    fn dropping_the_client_stops_it_and_waits_for_it() {
        let ended = Arc::new(AtomicBool::new(false));
        let seen = ended.clone();
        let client = spawn(move |stop| {
            while !stop.asked() {
                std::thread::sleep(Duration::from_millis(10));
            }
            // A connection takes a moment to close.
            std::thread::sleep(Duration::from_millis(200));
            seen.store(true, Ordering::SeqCst);
            Ok(())
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!ended.load(Ordering::SeqCst));
        drop(client);
        assert!(ended.load(Ordering::SeqCst));
    }

    /// A client stuck where no stop reaches it, as at a Keychain prompt nobody
    /// answers, does not keep `serve` from returning.
    #[test]
    fn a_stuck_client_is_waited_for_only_so_long() {
        let (release, stuck) = mpsc::channel::<()>();
        let mut client = spawn(move |_| {
            let _ = stuck.recv();
            Ok(())
        });
        // Longer than a store write waits for another writer.
        assert!(client.patience > Duration::from_secs(30));
        client.patience = Duration::from_millis(200);
        let (done, dropped) = mpsc::channel();
        std::thread::spawn(move || {
            drop(client);
            done.send(())
        });
        dropped
            .recv_timeout(Duration::from_secs(10))
            .expect("the drop waited on a stuck client");
        drop(release);
    }

    /// A data folder whose store records the notes folder beside it.
    pub(super) struct Home {
        pub(super) dirs: Dirs,
        pub(super) vault: Vault,
        _root: tempfile::TempDir,
        _notes: tempfile::TempDir,
    }

    /// A home over a notes folder brain has read, or has not.
    fn home_with(read: bool) -> Home {
        let (root, notes) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let dirs = Dirs {
            data: root.path().to_path_buf(),
            ..Dirs::from_home(root.path())
        };
        let path = dirs.data.join(files::STORE);
        drop(db::open(&path, MIGRATIONS, Durability::Full).unwrap());
        let vault = Vault::open(notes.path()).unwrap();
        let home = Home {
            dirs,
            vault,
            _root: root,
            _notes: notes,
        };
        if read {
            home.store().new_record(&home.vault.root).unwrap();
        }
        home
    }

    pub(super) fn home() -> Home {
        home_with(true)
    }

    impl Home {
        fn daemon(&self) -> Lock {
            Lock::acquire(&self.dirs.data.join(files::DAEMON_LOCK)).unwrap()
        }

        pub(super) fn store(&self) -> Store {
            Store::open(&self.dirs.data).unwrap()
        }

        pub(super) fn vault_id(&self) -> String {
            self.store().vault_id(&self.vault.root).unwrap().unwrap()
        }

        /// An account of `vault` that is linked, with nothing asked of it.
        pub(super) fn linked(&self, vault: &str) {
            let store = self.store();
            store
                .wa_request(vault, WaRequest::Link, Timestamp::UNIX_EPOCH)
                .unwrap();
            store.wa_drop_request(WaRequest::Link).unwrap();
            store.wa_set_state(WaState::Linked).unwrap();
        }

        fn request(&self) -> Option<WaRequest> {
            self.store().wa_account().unwrap().and_then(|a| a.request)
        }

        fn ask(&self) -> anyhow::Result<String> {
            request_link(&self.dirs, &self.vault, Timestamp::UNIX_EPOCH)
        }

        /// Where no window can open, a link is refused and nothing else is tried.
        fn windowless(&self) -> bool {
            if dialog::supported() {
                return false;
            }
            let said = format!("{:#}", self.ask().unwrap_err());
            assert!(said.contains("macOS only"), "{said}");
            assert_eq!(self.request(), None);
            true
        }
    }

    #[test]
    fn a_link_needs_a_running_daemon_then_waits_for_the_window() {
        let h = home();
        if h.windowless() {
            return;
        }
        let said = format!("{:#}", h.ask().unwrap_err());
        assert!(said.contains("brain is not running"), "{said}");
        assert_eq!(h.request(), None);
        let _daemon = h.daemon();
        assert_eq!(
            h.ask().unwrap(),
            "waiting for the window: brain is asking you on your screen, and nothing is linked \
             until you say yes"
        );
        assert_eq!(h.request(), Some(WaRequest::Link));
    }

    #[test]
    fn a_link_already_made_asks_only_for_what_is_left() {
        let h = home();
        if h.windowless() {
            return;
        }
        let _daemon = h.daemon();
        h.linked(&h.vault_id());
        assert_eq!(
            h.ask().unwrap(),
            "brain is opening the window to choose which chats to keep out"
        );
        assert_eq!(h.request(), Some(WaRequest::Link));
        h.store().wa_drop_request(WaRequest::Link).unwrap();
        h.store().wa_destroy(|tx| tx.set_reviewed()).unwrap();
        assert_eq!(h.ask().unwrap(), "WhatsApp is already linked");
        assert_eq!(h.request(), None);
        // One that stopped is linked again through the window.
        h.store().wa_set_state(WaState::Attention).unwrap();
        assert!(h.ask().unwrap().starts_with("waiting for the window"));
        assert_eq!(h.request(), Some(WaRequest::Link));
    }

    /// A no in the window drops the request there is, so a link must not take an unlink's place,
    /// nor the place of the window that asks what the unlink left.
    #[test]
    fn a_link_does_not_replace_a_pending_unlink_or_its_window() {
        let h = home();
        if h.windowless() {
            return;
        }
        let _daemon = h.daemon();
        h.linked(&h.vault_id());
        h.store().wa_set_state(WaState::Attention).unwrap();
        for pending in [WaRequest::Unlink, WaRequest::Erase] {
            h.store()
                .wa_request(&h.vault_id(), pending, Timestamp::UNIX_EPOCH)
                .unwrap();
            let said = format!("{:#}", h.ask().unwrap_err());
            assert!(said.contains("still unlinking"), "{said}");
            assert_eq!(h.request(), Some(pending));
        }
    }

    #[test]
    fn a_link_waits_for_a_notes_folder_brain_has_read() {
        let h = home_with(false);
        if h.windowless() {
            return;
        }
        let _daemon = h.daemon();
        let said = format!("{:#}", h.ask().unwrap_err());
        assert!(said.contains("has not read your notes folder"), "{said}");
        assert_eq!(h.request(), None);
    }

    #[test]
    fn a_link_of_another_notes_folder_is_not_taken_over() {
        let h = home();
        if h.windowless() {
            return;
        }
        let _daemon = h.daemon();
        let other = tempfile::tempdir().unwrap();
        let other = Vault::open(other.path()).unwrap();
        h.store().new_record(&other.root).unwrap();
        let theirs = h.store().vault_id(&other.root).unwrap().unwrap();
        h.linked(&theirs);
        let said = format!("{:#}", h.ask().unwrap_err());
        assert!(said.contains("another notes folder"), "{said}");
        assert_eq!(h.request(), None);
        // An unlinked row binds no folder.
        h.store().wa_set_state(WaState::Unlinked).unwrap();
        h.ask().unwrap();
        let account = h.store().wa_account().unwrap().unwrap();
        assert_eq!(account.vault, h.vault_id());
    }

    impl Home {
        pub(super) fn index(&self) -> Index {
            let path = self.dirs.data.join(files::INDEX);
            let kept = db::Durability::Normal;
            drop(db::open(&path, db::INDEX_MIGRATIONS, kept).unwrap());
            Index::open(&self.dirs.data).unwrap()
        }

        pub(super) fn sql(&self) -> rusqlite::Connection {
            let store = self.dirs.data.join(files::STORE);
            db::open(&store, MIGRATIONS, Durability::Full).unwrap()
        }

        pub(super) fn run(&self, sql: &str) {
            self.sql().execute_batch(sql).unwrap();
        }

        /// The person's yes to unholding everyone held, as a window gives it: a hold goes from
        /// the file beside the store only that way.
        pub(super) fn lift_holds(&self) {
            let hashes: Vec<Vec<u8>> = {
                let conn = self.sql();
                let mut st = conn
                    .prepare("SELECT DISTINCT jid_hash FROM wa_holds")
                    .unwrap();
                let rows = st.query_map([], |r| r.get(0)).unwrap();
                rows.map(Result::unwrap).collect()
            };
            let store = self.store();
            let at = Timestamp::UNIX_EPOCH;
            store
                .wa_write(|tx| {
                    for by in [HeldBy::Person, HeldBy::Crm] {
                        tx.ask_lift(&hashes, by, None, at)?;
                    }
                    Ok(())
                })
                .unwrap();
            store
                .wa_answer_lift(&store.wa_lifts(at).unwrap(), true)
                .unwrap();
        }

        pub(super) fn queue(&self, path: &str) {
            self.sql()
                .execute(
                    "INSERT INTO wa_purge(vault, path, queued_at) VALUES (?1, ?2, 'x')",
                    [self.vault_id().as_str(), path],
                )
                .unwrap();
        }

        fn queued(&self) -> Vec<String> {
            let queued = self.store().wa_purges(&self.vault_id()).unwrap();
            queued.into_iter().map(|(_, path, _)| path).collect()
        }

        pub(super) fn put(&self, rel: &str) {
            let rel = Path::new(rel);
            write_atomic(&self.vault.root, rel, b"words", Privacy::Normal).unwrap();
        }

        fn purge(&self, idx: &mut Index) -> anyhow::Result<()> {
            let now = Timestamp::UNIX_EPOCH;
            purge(&self.dirs, &self.store(), &self.vault, idx, now)
        }
    }

    #[test]
    fn status_says_each_stopped_day_once_and_none_of_a_held_chat() {
        let h = home();
        h.linked(&h.vault_id());
        h.run(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 SELECT 1, id, X'01', 'Ana', 0 FROM vaults;
             INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 SELECT 2, id, X'02', 'Zebra', 0 FROM vaults;
             INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'02', 'person');
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, rendered_at)
                 VALUES (1, '2026-12-04', 1, 'a.md', X'00', 1, 'x'),
                     (1, '2026-12-04', 2, 'b.md', X'00', 1, 'x'),
                     (1, '2026-12-05', 1, 'c.md', X'00', 0, 'x'),
                     (2, '2026-12-04', 1, 'd.md', X'00', 1, 'x');",
        );
        let said = || status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap();

        let first = said();

        let told = "brain no longer writes the note of \"Ana\" for 2026-12-04: it is gone, or is \
                    not what brain wrote. Ask to resume that day to have it written again";
        assert_eq!(first.matches(told).count(), 1, "{first}");
        assert_eq!(first.matches("no longer writes").count(), 1, "{first}");
        assert!(!said().contains("no longer writes"));
        // A hold lifted, its day is told of then.
        h.lift_holds();
        assert!(said().contains("the note of \"Zebra\" for 2026-12-04"));
    }

    #[test]
    fn a_day_asked_for_that_cannot_be_written_is_said_and_not_tried_again() {
        let h = home();
        h.linked(&h.vault_id());
        h.run(
            "UPDATE wa_account SET reviewed = 1;
             UPDATE vaults SET save_folder = '';
             INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 SELECT 1, id, X'01', 'Ana', 0 FROM vaults;
             INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
                 VALUES (1, X'01', 'M', 0, '2026-12-04', 'text', 'one');
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, resume_asked,
                 rendered_at)
                 VALUES (1, '2026-12-04', 1, 'whatsapp/Ana/2026-12-04.md', X'00', 1, 1, 'x');",
        );
        // A folder where the ignore file goes.
        create_dir_private(&h.vault.root.join("whatsapp").join(".gitignore")).unwrap();
        let mut idx = h.index();
        let mut tend = || {
            let mut kept = Tending::default();
            tend(
                &h.dirs,
                &h.vault,
                &mut idx,
                &mut kept,
                Timestamp::UNIX_EPOCH,
            )
        };
        let asked = || h.store().wa_resumes(&h.vault_id()).unwrap().len();

        let said = format!("{:#}", tend().unwrap_err());

        assert!(
            said.starts_with("brain could not write a chat's note"),
            "{said}"
        );
        assert_eq!(asked(), 0);
        let told = status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap();
        assert!(
            told.contains("did not write the note of \"Ana\" for 2026-12-04 again"),
            "{told}"
        );
        tend().unwrap();

        // With the notes folder away nothing is tried, and nothing made where it was.
        h.store()
            .wa_ask_resume(1, "2026-12-04".parse().unwrap())
            .unwrap();
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();
        let waited = tend();
        let made = root.exists();
        rename_within(parent, &away, name).unwrap();
        waited.unwrap();
        assert!(!made);
        assert_eq!(asked(), 1);
    }

    /// What `status` says of the linked account.
    fn told(h: &Home) -> String {
        status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap()
    }

    /// Ana says "quokka words" as the message `id`, on `day`.
    fn said_on(h: &Home, day: Date, id: &str) {
        h.store()
            .wa_write(|tx| {
                let chat = tx.chat(&[1; 32], "Ana", false)?;
                tx.line(&WaLine {
                    chat,
                    sender: &[1; 32],
                    msg_id: id,
                    at: Timestamp::UNIX_EPOCH,
                    day,
                    utc_offset: 0,
                    sender_name: "Ana",
                    kind: "text",
                    text: Some("quokka words"),
                    quote: None,
                    media_ref: None,
                })
            })
            .unwrap();
    }

    /// Ana deletes the message `id` for everyone.
    fn take_back(h: &Home, id: &str) {
        let one = [1; 32];
        let of = WaNamed {
            chats: [&one, &one],
            senders: [&one, &one],
            msg_id: id,
        };
        h.store()
            .wa_write(|tx| {
                tx.change(
                    &of,
                    WaChange::Delete {
                        kind: DELETED,
                        utc_offset: 0,
                    },
                    1,
                )
            })
            .unwrap();
    }

    /// A linked, reviewed account whose notes go at the vault's root.
    fn reviewed() -> Home {
        let h = home();
        h.linked(&h.vault_id());
        h.run("UPDATE wa_account SET reviewed = 1; UPDATE vaults SET save_folder = ''");
        h
    }

    /// One look of the daemon's, `later` after the epoch.
    fn look(h: &Home, idx: &mut Index, later: SignedDuration) -> anyhow::Result<()> {
        let now = Timestamp::UNIX_EPOCH + later;
        tend(&h.dirs, &h.vault, idx, &mut Tending::default(), now)
    }

    /// The daemon looks several times a second, linked or not, so it opens the store once. A look
    /// that opened it again would have to migrate it from the version set here, and could not.
    #[test]
    fn the_daemons_looks_share_one_connection_to_the_store() {
        let h = home();
        let mut idx = h.index();
        let mut kept = Tending::default();
        let mut look = || {
            let now = Timestamp::UNIX_EPOCH;
            tend(&h.dirs, &h.vault, &mut idx, &mut kept, now)
        };
        look().unwrap();
        let behind = MIGRATIONS.len() - 1;
        h.run(&format!(
            "UPDATE meta SET value = '{behind}' WHERE key = 'schema_version'"
        ));
        assert!(Store::open(&h.dirs.data).is_err());

        look().expect("the store was opened again");
    }

    /// The connection the daemon keeps refuses a store a newer brain has migrated under it, as
    /// every other door does, and takes nothing from it.
    #[test]
    fn a_look_leaves_a_newer_brains_store_alone() {
        let h = home();
        let mut idx = h.index();
        let mut kept = Tending::default();
        let mut look = || {
            let now = Timestamp::UNIX_EPOCH;
            tend(&h.dirs, &h.vault, &mut idx, &mut kept, now)
        };
        look().unwrap();
        let file = "whatsapp/Ana/2026-12-04.md";
        h.put(file);
        h.queue("whatsapp/Ana");
        // Opened while it still can be.
        let sql = h.sql();
        let version = |to: &str| {
            let set = "UPDATE meta SET value = ?1 WHERE key = 'schema_version'";
            sql.execute(set, [to]).unwrap();
        };
        version("999");

        let said = look();

        let there = h.vault.root.join(file).exists();
        assert!(there, "a file a newer brain's store listed was deleted");
        let said = format!("{:#}", said.unwrap_err());
        let ours = MIGRATIONS.len().to_string();
        let why = format!("newer than this brain's {ours}; update brain");
        assert!(said.contains(&why), "{said}");
        version(&ours);
        assert_eq!(h.queued(), ["whatsapp/Ana"]);
    }

    fn count(h: &Home, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        h.sql().query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn status_counts_each_day_that_may_still_have_withdrawn_words() {
        let h = reviewed();
        let mut idx = h.index();
        let days = ["2026-12-04", "2026-12-05"];
        for (id, day) in ["a", "b"].into_iter().zip(days) {
            said_on(&h, day.parse().unwrap(), id);
        }
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        let files = days.map(|day| format!("whatsapp/Ana/{day}.md"));
        for file in &files {
            let mine = std::fs::read_to_string(h.vault.root.join(file)).unwrap() + "and my own\n";
            let rel = Path::new(file);
            write_atomic(&h.vault.root, rel, mine.as_bytes(), Privacy::Normal).unwrap();
        }
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        take_back(&h, "a");
        take_back(&h, "b");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();

        let two = "2 day notes of yours may still have words their senders have since edited \
                   or deleted";
        assert!(told(&h).contains(two), "{}", told(&h));

        // A file that is gone has nothing left to say.
        remove(&h.vault.root.join(&files[0])).unwrap();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let one = "1 day note of yours may still have words their sender has since edited or \
                   deleted";
        assert!(told(&h).contains(one), "{}", told(&h));
    }

    #[test]
    fn a_look_drops_the_edits_that_waited_too_long() {
        let h = reviewed();
        h.run(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 SELECT 1, id, X'01', 'Ana', 0 FROM vaults;
             INSERT INTO wa_pending(chat, sender, msg_id, kind, text, edited_at, parked_at)
                 VALUES (1, X'01', 'M', 'text', 'edited', 0, 0),
                     (1, X'01', 'N', 'text', 'edited', 0, 1);",
        );
        let mut idx = h.index();
        let week = SignedDuration::from_hours(7 * 24);

        look(&h, &mut idx, week).unwrap();
        assert_eq!(count(&h, "wa_pending"), 2);
        look(&h, &mut idx, week + SignedDuration::from_secs(1)).unwrap();
        assert_eq!(count(&h, "wa_pending"), 1);
    }

    /// What a look cannot purge now is still owed at the next.
    #[test]
    fn withdrawn_words_are_owed_until_the_folder_and_the_traces_give_them_up() {
        let h = reviewed();
        let mut idx = h.index();
        said_on(&h, "2026-12-04".parse().unwrap(), "M");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        // With nothing taken back, a look reads no note.
        h.put("mine.md");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        let vault = h.vault_id();
        let paths = ["mine.md".to_string()];
        assert!(h.store().notes_under(&vault, &paths).unwrap().is_empty());

        let traces = Path::new(brain_reflex::TRACES);
        write_atomic(&h.dirs.data, traces, b"no database", Privacy::Private).unwrap();
        take_back(&h, "M");
        let said = look(&h, &mut idx, SignedDuration::ZERO).unwrap_err();
        assert!(format!("{said:#}").contains("next time"), "{said:#}");
        assert_eq!(count(&h, "wa_withdrawn"), 1);

        remove(&h.dirs.data.join(traces)).unwrap();
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();
        let waited = look(&h, &mut idx, SignedDuration::ZERO);
        let owed = count(&h, "wa_withdrawn");
        rename_within(parent, &away, name).unwrap();
        // A folder that is away is waited for, not failed over at each look.
        waited.unwrap();
        assert_eq!(owed, 1);

        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        assert_eq!(count(&h, "wa_withdrawn"), 0);
    }

    /// A day brain no longer writes keeps the words a sender takes back: the file is the
    /// person's. `status` says so, by a count, until the day is written again.
    #[test]
    fn a_withdrawn_line_in_a_stopped_day_is_said_in_status() {
        for moved in [false, true] {
            let h = reviewed();
            let day: Date = "2026-12-04".parse().unwrap();
            said_on(&h, day, "M");
            let mut idx = h.index();
            let tend = |idx: &mut Index| {
                let mut kept = Tending::default();
                let epoch = Timestamp::UNIX_EPOCH;
                tend(&h.dirs, &h.vault, idx, &mut kept, epoch).unwrap();
            };
            tend(&mut idx);
            let written = h.vault.root.join("whatsapp/Ana/2026-12-04.md");
            let theirs = match moved {
                false => written.clone(),
                true => h.vault.root.join("mine.md"),
            };
            let mut text = std::fs::read_to_string(&written).unwrap();
            text.push_str("and my own\n");
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            if moved {
                rename_within(
                    &h.vault.root,
                    Path::new("whatsapp/Ana/2026-12-04.md"),
                    Path::new("mine.md"),
                )
                .unwrap();
            } else {
                let rel = Path::new("whatsapp/Ana/2026-12-04.md");
                write_atomic(&h.vault.root, rel, text.as_bytes(), Privacy::Normal).unwrap();
            }
            let said = || told(&h);
            let still = "1 day note of yours may still have words their sender has since \
                         edited or deleted";
            assert!(!said().contains(still), "{}", said());

            take_back(&h, "M");
            // Not yet looked at: the day is brain's to write until a look finds otherwise.
            assert!(!said().contains(still), "{}", said());
            tend(&mut idx);
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();

            let told = said();
            let line = told.lines().find(|line| line.contains(still));
            assert_eq!(line, Some(still), "moved {moved}: {told}");
            assert!(said().contains(still), "not once only: {}", said());
            let left = std::fs::read_to_string(&theirs).unwrap();
            assert!(left.contains("quokka words"), "{left}");
            // A held chat's days are not counted.
            h.run(
                "INSERT INTO wa_holds(jid_hash, held_by)
                 SELECT jid_hash, 'person' FROM wa_chats",
            );
            assert!(!said().contains(still), "{}", said());
            h.lift_holds();

            h.store().wa_ask_resume(1, day).unwrap();
            tend(&mut idx);

            let again = std::fs::read_to_string(&written).unwrap();
            assert!(again.ends_with("Ana: [deleted by sender]\n"), "{again}");
            assert!(!again.contains("quokka words"), "{again}");
            assert!(!said().contains(still), "{}", said());
            let marks: i64 = h
                .sql()
                .query_row("SELECT count(*) FROM wa_withdrawn", [], |r| r.get(0))
                .unwrap();
            assert_eq!(marks, 0, "moved {moved}");
            // What the person had there is theirs still, in the archive when it stood where the
            // new file goes.
            let kept = match moved {
                false => h.vault.root.join("_archive/whatsapp/Ana/2026-12-04.md"),
                true => theirs,
            };
            assert!(
                std::fs::read_to_string(kept)
                    .unwrap()
                    .contains("quokka words")
            );
        }
    }

    /// A day brain no longer writes keeps its file, and nothing else keeps what brain wrote of
    /// it once the words are taken back. A company's hold can leave such a day waiting to be
    /// written for good.
    #[test]
    fn a_stopped_days_traces_give_up_withdrawn_words() {
        for held_words in [false, true] {
            let h = reviewed();
            let mut idx = h.index();
            for id in ["a", "b"] {
                said_on(&h, "2026-12-04".parse().unwrap(), id);
            }
            look(&h, &mut idx, SignedDuration::ZERO).unwrap();
            let file = "whatsapp/Ana/2026-12-04.md".to_string();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            let named = traced(&h, std::slice::from_ref(&file));
            let rel = Path::new(&file);
            write_atomic(&h.vault.root, rel, b"my own\n", Privacy::Normal).unwrap();
            if held_words {
                h.run("UPDATE wa_days SET stopped = 1, held_words = 1");
            }

            take_back(&h, "a");
            look(&h, &mut idx, SignedDuration::ZERO).unwrap();

            assert!(!named(), "held words {held_words}");
            let one = "1 day note of yours may still have words";
            assert!(told(&h).contains(one), "{}", told(&h));
            // What is recorded of their file since is not purged at every look.
            let named = traced(&h, std::slice::from_ref(&file));
            look(&h, &mut idx, SignedDuration::ZERO).unwrap();
            assert!(named(), "held words {held_words}");
            // It is, once more is taken back.
            take_back(&h, "b");
            look(&h, &mut idx, SignedDuration::ZERO).unwrap();
            assert!(!named(), "held words {held_words}");
        }
    }

    /// A held chat's days are not written either. Its traces give the words up all the same, and
    /// the day is purged once more when an unhold has it written.
    #[test]
    fn a_held_chats_traces_give_up_withdrawn_words() {
        let h = reviewed();
        let mut idx = h.index();
        said_on(&h, "2026-12-04".parse().unwrap(), "a");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        let file = "whatsapp/Ana/2026-12-04.md".to_string();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let named = traced(&h, std::slice::from_ref(&file));
        h.run(
            "INSERT INTO wa_holds(jid_hash, held_by)
             SELECT jid_hash, 'person' FROM wa_chats",
        );

        take_back(&h, "a");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();

        assert!(!named());
        assert_eq!(count(&h, "wa_withdrawn"), 1);
        h.lift_holds();
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        assert_eq!(count(&h, "wa_withdrawn"), 0);
    }

    /// A day that shrank has a part no longer: a note at that path is not the day's.
    #[test]
    fn status_does_not_count_a_part_the_day_no_longer_has() {
        let h = reviewed();
        let mut idx = h.index();
        said_on(&h, "2026-12-04".parse().unwrap(), "a");
        look(&h, &mut idx, SignedDuration::ZERO).unwrap();
        h.put("whatsapp/Ana/2026-12-04-2.md");
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.run(
            "UPDATE wa_days SET stopped = 1;
             INSERT INTO wa_withdrawn(chat, day, path)
                 VALUES (1, '2026-12-04', 'whatsapp/Ana/2026-12-04-2.md')",
        );
        let still = "may still have words";
        assert!(!told(&h).contains(still), "{}", told(&h));

        // The part it has is counted.
        h.run(
            "INSERT INTO wa_withdrawn(chat, day, path)
                 VALUES (1, '2026-12-04', 'whatsapp/Ana/2026-12-04.md')",
        );
        assert!(told(&h).contains(still), "{}", told(&h));
    }

    #[test]
    fn a_purge_waits_for_a_notes_folder_that_is_away() {
        let h = home();
        let mut idx = h.index();
        h.put("chat/day.md");
        h.queue("chat/day.md");
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();
        let waited = h.purge(&mut idx);
        // Read while it is away: nothing may count as deleted.
        let owed = h.queued();
        rename_within(parent, &away, name).unwrap();

        let said = format!("{:#}", waited.unwrap_err());
        assert!(said.contains("to be back"), "{said}");
        assert_eq!(owed, ["chat/day.md"]);
        assert!(root.join("chat/day.md").exists());
        h.purge(&mut idx).unwrap();
        assert!(!root.join("chat/day.md").exists());
        assert!(h.queued().is_empty());
    }

    /// Records a call that read the first note at or under `under`, and gives what says whether a
    /// trace still names that note.
    fn traced(h: &Home, under: &[String]) -> impl Fn() -> bool + use<> {
        let notes = h.store().notes_under(&h.vault_id(), under).unwrap();
        let source = format!("note:{}", notes[0]);
        let records = calls::Records::start().unwrap();
        let reply = format!("<note id=\"{}\">", notes[0]);
        records.record(&h.dirs.data, "mcp", "read", json!({}), &reply, false);
        records.flush();
        let data = h.dirs.data.clone();
        let named = move || {
            let traces = brain_reflex::TRACES;
            [traces.to_string(), format!("{traces}-wal")]
                .iter()
                .filter_map(|file| std::fs::read(data.join(file)).ok())
                .any(|bytes| bytes.windows(source.len()).any(|w| w == source.as_bytes()))
        };
        assert!(named(), "no trace names the note");
        named
    }

    /// No later pass is waited for: once the queue lets a file go, no trace names its note.
    #[test]
    fn a_purge_takes_the_traces_itself() {
        let h = home();
        let mut idx = h.index();
        h.put("chat/day.md");
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let named = traced(&h, &["chat".to_string()]);
        h.queue("chat");

        h.purge(&mut idx).unwrap();

        assert!(!named());
    }

    /// A group's day note brain wrote, `text` as it wrote it.
    fn group_day(h: &Home, day: u8, text: &str, stopped: bool) -> String {
        let path = format!("0-inbox/whatsapp/club/2026-12-0{day}.md");
        h.put(&path);
        let wrote: [u8; 32] = Sha256::digest(text).into();
        let conn = h.sql();
        conn.execute(
            "INSERT OR IGNORE INTO wa_chats(id, vault, jid_hash, name, is_group)
             VALUES (1, ?1, X'0C', 'Club', 1)",
            [h.vault_id()],
        )
        .unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO wa_folders(vault, dir, jid_hash) VALUES (?1, 'club', X'0C')",
            [h.vault_id()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
             VALUES (1, X'0A', ?1, 0, ?1, 'text', 'held words')",
            [format!("2026-12-0{day}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, rendered_at)
             VALUES (1, ?1, 1, ?2, ?3, ?4, 'x')",
            rusqlite::params![format!("2026-12-0{day}"), path, wrote, stopped],
        )
        .unwrap();
        path
    }

    #[test]
    fn a_companys_hold_deletes_only_the_group_days_brain_still_owns() {
        let h = home();
        let mut idx = h.index();
        // `put` writes "words".
        let untouched = group_day(&h, 1, "words", false);
        let edited = group_day(&h, 2, "what brain wrote", false);
        let stopped = group_day(&h, 3, "words", true);
        let moved = group_day(&h, 4, "words", false);
        let deleted = group_day(&h, 9, "words", false);
        h.put("plain.md");
        // Where a day of another notes folder says its file is.
        h.put("a.md");
        h.sql()
            .execute(
                "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, rendered_at)
                 VALUES (1, '2026-11-30', 1, 'plain.md', X'00', 1, 'x')",
                [],
            )
            .unwrap();
        // Brain's own, with nobody's held words in it.
        let others_only = group_day(&h, 8, "words", false);
        h.sql()
            .execute(
                "UPDATE wa_lines SET sender = X'0B' WHERE day = '2026-12-08'",
                [],
            )
            .unwrap();
        let archived = format!("_archive/{untouched}");
        h.put(&archived);
        // A day that has no file, and days of another notes folder.
        h.sql()
            .execute_batch(
                "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text)
                     VALUES (1, X'0A', 'e', 0, '2026-12-05', 'text', 'held words');
                 INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
                     VALUES (1, '2026-12-05', 1, '', X'00', 'x');
                 INSERT INTO vaults(id, path, save_folder, made)
                     VALUES ('w', '/elsewhere', 'x', 0);
                 INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                     VALUES (2, 'w', X'0D', 'Other', 1);
                 INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped,
                         rendered_at, held_words)
                     VALUES (2, '2026-12-06', 1, 'a.md', X'00', 0, 'x', 1),
                         (2, '2026-12-07', 1, 'b.md', X'00', 1, 'x', 1);",
            )
            .unwrap();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let mine = Path::new("mine.md");
        rename_within(&h.vault.root, Path::new(&moved), mine).unwrap();
        remove(&h.vault.root.join(&deleted)).unwrap();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        let seen = |idx: &Index, path: &str| idx.lookup(path).unwrap().is_some();
        assert!(seen(&idx, &edited) && seen(&idx, "mine.md"));
        h.linked(&h.vault_id());
        let status = || status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap();
        assert!(!status().contains("day note"), "{}", status());

        h.store()
            .wa_destroy(|tx| {
                tx.hold(
                    &[0x0A],
                    HeldBy::Crm,
                    Delete::Now,
                    Timestamp::UNIX_EPOCH,
                    &|_| [0; 32],
                )
            })
            .unwrap();

        // A day only moved was not changed, and after an unhold nobody is kept out.
        let one = "brain leaves 1 day note of yours out of its answers: words in it came under \
                   a hold";
        assert!(status().contains(one), "{}", status());
        // Out of every answer before the daemon has looked at them.
        assert!(!seen(&idx, &edited) && !seen(&idx, &stopped) && !seen(&idx, &untouched));
        assert!(!seen(&idx, "mine.md"));
        h.purge(&mut idx).unwrap();

        assert!(!h.vault.root.join(&untouched).exists());
        assert!(!h.vault.root.join(&archived).exists());
        for kept in [&edited, &stopped] {
            assert!(h.vault.root.join(kept).exists(), "{kept}");
            assert!(!seen(&idx, kept), "{kept}");
        }
        let days: Vec<(String, bool, bool)> = h
            .sql()
            .prepare(
                "SELECT day, stopped, held_words FROM wa_days
                 WHERE day LIKE '2026-12-%' ORDER BY day",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let day = |day: &str, stopped, held| (format!("2026-12-0{day}"), stopped, held);
        let kept = |at| day(at, true, true);
        let others = [day("6", false, true), kept("7")];
        let no_file = day("5", false, false);
        let mut expected = vec![kept("2"), kept("3"), kept("4"), no_file];
        expected.extend(others);
        expected.push(day("8", false, false));
        expected.push(day("9", false, true));
        assert_eq!(days, expected);
        assert!(h.vault.root.join(&others_only).exists());
        let counted = |n: u8| {
            format!(
                "brain leaves {n} day notes of yours out of its answers: words in them came \
                 under a hold"
            )
        };
        elsewhere(&h, "e1", "w.md", &stopped);
        h.sql()
            .execute(
                "INSERT INTO wa_purge(vault, path, queued_at) VALUES ('w', ?1, 'x')",
                [&edited],
            )
            .unwrap();
        assert!(status().contains(&counted(3)), "{}", status());
        // One the person has deleted since has no words left to speak of, from the first pass
        // that misses it.
        remove(&h.vault.root.join(&stopped)).unwrap();
        for pass in ["missed", "gone"] {
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            assert!(status().contains(&counted(2)), "{pass}: {}", status());
        }
    }

    /// A note of another notes folder, now at `at`, that was once at `was`, a path this one has
    /// too.
    fn elsewhere(h: &Home, id: &str, at: &str, was: &str) {
        h.sql()
            .execute_batch(&format!(
                "INSERT OR IGNORE INTO vaults(id, path, save_folder, made)
                     VALUES ('w', '/elsewhere', 'x', 0);
                 INSERT OR IGNORE INTO sources(id, vault, kind, name, path)
                     VALUES (900, 'w', 'home', 'w', '');
                 INSERT INTO notes(
                         id, source, path, size, mtime_ns, file_hash, words_hash, here, first_seen)
                     VALUES ('{id}', 900, '{at}', 0, 0, X'00', X'00', 1, 'x');
                 INSERT INTO history(note, at, what, old_path, new_path, who)
                     VALUES ('{id}', 'x', 'moved', '{was}', '{at}', 'pass');"
            ))
            .unwrap();
    }

    fn hold(h: &Home, hash: u8, by: HeldBy) {
        h.store()
            .wa_destroy(|tx| {
                let epoch = Timestamp::UNIX_EPOCH;
                tx.hold(&[hash], by, Delete::Now, epoch, &|_| [0; 32])
            })
            .unwrap();
    }

    /// A later hold of the group forgets its days, and the file the person moved out of its
    /// folder is still there with the words.
    #[test]
    fn holding_the_group_does_not_bring_a_kept_day_back() {
        for (indexed, judged) in [(true, false), (true, true), (false, false)] {
            let case = format!("indexed {indexed}, judged {judged}");
            let h = home();
            let mut idx = h.index();
            let day = group_day(&h, 1, "what brain wrote", false);
            // A day of the group with nobody's held words, and a marked day of another group.
            group_day(&h, 8, "words", false);
            h.sql()
                .execute_batch(
                    "UPDATE wa_lines SET sender = X'0B' WHERE day = '2026-12-08';
                     INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                         SELECT 2, id, X'0D', 'Other', 1 FROM vaults;",
                )
                .unwrap();
            h.put("other.md");
            h.sql()
                .execute(
                    "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at,
                         held_words)
                     VALUES (2, '2026-12-01', 1, 'other.md', X'00', 'x', 1)",
                    [],
                )
                .unwrap();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            h.linked(&h.vault_id());
            hold(&h, 0x0A, HeldBy::Crm);
            rename_within(&h.vault.root, Path::new(&day), Path::new("mine.md")).unwrap();
            if indexed {
                idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            }
            if judged {
                h.purge(&mut idx).unwrap();
            }

            elsewhere(&h, "e1", "w.md", &day);
            hold(&h, 0x0C, HeldBy::Person);
            h.purge(&mut idx).unwrap();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();

            assert!(h.vault.root.join("mine.md").exists(), "{case}");
            assert!(idx.lookup("mine.md").unwrap().is_none(), "{case}");
            let kept: i64 = h
                .sql()
                .query_row("SELECT count(*) FROM wa_kept", [], |r| r.get(0))
                .unwrap();
            // The moved day and the one brain deleted: every day of the held group, and none of
            // the other's.
            assert_eq!(kept, 2, "{case}");
            let said = status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap();
            // The moved day of the held group, and the other group's, which is not as written.
            assert!(said.contains("2 day notes of yours"), "{case}: {said}");
        }
    }

    /// A day the person moved before their own hold of its chat stays on disk, and is as much of
    /// the held chat as what brain deletes.
    #[test]
    fn a_day_moved_before_the_persons_own_hold_is_kept_out() {
        for indexed in [true, false] {
            let h = home();
            let mut idx = h.index();
            let day = group_day(&h, 1, "words", false);
            let (mine, other) = ("0-inbox/mine.md", "0-inbox/other.md");
            h.put(other);
            h.sql()
                .execute_batch(&format!(
                    "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                         SELECT 2, id, X'0D', 'Other', 1 FROM vaults;
                     INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
                         VALUES (2, '2026-12-01', 1, '{other}', X'00', 'x');"
                ))
                .unwrap();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            rename_within(&h.vault.root, Path::new(&day), Path::new(mine)).unwrap();
            if indexed {
                idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
            }

            hold(&h, 0x0C, HeldBy::Person);
            h.purge(&mut idx).unwrap();
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();

            assert!(h.vault.root.join(mine).exists(), "indexed {indexed}");
            assert!(idx.lookup(mine).unwrap().is_none(), "indexed {indexed}");
            assert!(idx.lookup(other).unwrap().is_some(), "indexed {indexed}");
            let listed: Vec<_> = crate::inbox::paths(&h.vault, &idx).unwrap().collect();
            assert_eq!(listed, [Path::new(other)], "indexed {indexed}");
        }
    }

    /// A day that is not at its path and not seen anywhere else is not settled: the person
    /// deleted it, or the folder there is an empty stand-in for theirs.
    #[test]
    fn a_day_whose_file_is_not_there_is_not_marked() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();
        let days = |sql: &str| -> i64 {
            let sql = format!("SELECT count(*) FROM wa_days {sql}");
            h.sql().query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        // Seen elsewhere once, and then nowhere.
        let mine = Path::new("mine.md");
        rename_within(&h.vault.root, Path::new(&path), mine).unwrap();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        remove(&h.vault.root.join(mine)).unwrap();
        elsewhere(&h, "e1", "w.md", &path);
        for pass in ["missed", "gone"] {
            idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();

            h.purge(&mut idx).unwrap();

            assert_eq!(days("WHERE stopped = 0 AND held_words = 1"), 1, "{pass}");
        }

        h.put(&path);
        h.purge(&mut idx).unwrap();

        assert!(!h.vault.root.join(&path).exists());
        assert_eq!(days(""), 0);
    }

    #[test]
    fn status_counts_no_day_that_is_still_to_be_deleted() {
        let h = home();
        let mut idx = h.index();
        group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.linked(&h.vault_id());
        hold(&h, 0x0A, HeldBy::Crm);

        // The group's folder is queued, and the daemon has not been at it.
        hold(&h, 0x0C, HeldBy::Person);

        let said = status(&h.dirs, Timestamp::UNIX_EPOCH).unwrap().unwrap();
        assert!(!said.contains("day note"), "{said}");
    }

    #[test]
    fn a_day_removed_but_not_recorded_is_still_purged() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();
        let named = traced(&h, std::slice::from_ref(&path));
        // The file goes and the record of it fails, as when the daemon dies in between.
        h.sql()
            .execute_batch(
                "CREATE TRIGGER dies BEFORE DELETE ON wa_days
                 BEGIN SELECT RAISE(ABORT, 'it died here'); END",
            )
            .unwrap();
        h.purge(&mut idx).unwrap_err();
        assert!(!h.vault.root.join(&path).exists() && named());
        h.sql().execute_batch("DROP TRIGGER dies").unwrap();

        h.purge(&mut idx).unwrap();

        let days: i64 = h
            .sql()
            .query_row("SELECT count(*) FROM wa_days", [], |r| r.get(0))
            .unwrap();
        assert_eq!(days, 0);
        assert_eq!(h.queued(), Vec::<String>::new());
        assert!(!named());
    }

    #[test]
    fn a_day_is_not_removed_unless_brain_could_say_so_first() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();
        h.sql()
            .execute_batch(
                "CREATE TRIGGER mute BEFORE UPDATE OF removing ON wa_days
                 BEGIN SELECT RAISE(ABORT, 'it could not be said'); END",
            )
            .unwrap();

        h.purge(&mut idx).unwrap_err();

        assert!(h.vault.root.join(&path).exists());
    }

    /// A file brain meant to delete, and the person moved before it could, is theirs.
    #[test]
    fn a_day_moved_while_it_was_being_removed_is_kept() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1, removing = 1", [])
            .unwrap();
        rename_within(&h.vault.root, Path::new(&path), Path::new("mine.md")).unwrap();
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();

        h.purge(&mut idx).unwrap();

        let stopped: i64 = h
            .sql()
            .query_row("SELECT count(*) FROM wa_days WHERE stopped = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stopped, 1);
        assert!(idx.lookup("mine.md").unwrap().is_none());
    }

    /// Once brain has deleted a day, what stands at its path later is not what was queued.
    #[test]
    fn a_new_file_at_a_deleted_days_path_stays() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        idx.reindex(&h.vault, Timestamp::UNIX_EPOCH).unwrap();
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();
        // Traces that cannot be opened leave the rest of the deleting owed.
        let traces = Path::new(brain_reflex::TRACES);
        write_atomic(&h.dirs.data, traces, b"no database", Privacy::Private).unwrap();
        h.purge(&mut idx).unwrap_err();
        assert!(!h.vault.root.join(&path).exists());

        h.put(&path);
        remove(&h.dirs.data.join(traces)).unwrap();
        h.purge(&mut idx).unwrap();

        assert!(h.vault.root.join(&path).exists());
        assert_eq!(h.queued(), Vec::<String>::new());
    }

    #[test]
    fn a_day_waiting_to_be_judged_is_not_judged_while_the_notes_folder_is_away() {
        let h = home();
        let mut idx = h.index();
        group_day(&h, 1, "words", false);
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();
        let waited = h.purge(&mut idx);
        rename_within(parent, &away, name).unwrap();

        assert!(waited.is_err());
        let stopped: i64 = h
            .sql()
            .query_row("SELECT count(*) FROM wa_days WHERE stopped = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stopped, 0, "a folder that is away says nothing of a day");
    }

    /// A day whose file cannot be read now is judged later.
    #[test]
    fn a_day_that_cannot_be_read_is_left_to_judge() {
        let h = home();
        let mut idx = h.index();
        let path = group_day(&h, 1, "words", false);
        remove(&h.vault.root.join(&path)).unwrap();
        // A folder where the note was cannot be read as one.
        h.put(&format!("{path}/inside.md"));
        h.sql()
            .execute("UPDATE wa_days SET held_words = 1", [])
            .unwrap();

        let said = format!("{:#}", h.purge(&mut idx).unwrap_err());

        assert!(said.contains("it tries again"), "{said}");
        let waiting = h.store().wa_days_to_judge(&h.vault_id()).unwrap();
        assert_eq!(waiting.len(), 1);
    }

    #[test]
    fn a_purge_leaves_a_folder_a_vault_only_left() {
        let h = home_with(false);
        let mut idx = h.index();
        let left = format!("left.{}", h.vault.root.to_string_lossy());
        let conn = h.sql();
        conn.execute(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/elsewhere', 'x', 0)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO meta(key, value) VALUES (?1, 'w')", [left])
            .unwrap();
        conn.execute(
            "INSERT INTO wa_purge(vault, path, queued_at) VALUES ('w', 'chat', 'x')",
            [],
        )
        .unwrap();
        h.put("chat/day.md");

        h.purge(&mut idx).unwrap();

        assert!(h.vault.root.join("chat/day.md").exists());
    }

    #[test]
    fn nothing_queued_is_nothing_to_wait_for() {
        let h = home();
        let mut idx = h.index();
        // The vault is one the store knows.
        h.queue("chat");
        h.purge(&mut idx).unwrap();
        let root = h.vault.root.clone();
        let (parent, name) = (root.parent().unwrap(), Path::new(root.file_name().unwrap()));
        let away = name.with_extension("away");
        rename_within(parent, name, &away).unwrap();

        let purged = h.purge(&mut idx);

        rename_within(parent, &away, name).unwrap();
        purged.unwrap();
    }

    /// With nothing deleted there is nothing for a pass to find, and a stuck entry is tried at
    /// every poll.
    #[test]
    fn a_purge_that_deleted_nothing_runs_no_pass() {
        let h = home();
        let mut idx = h.index();
        h.put("mine.md");
        h.queue("");

        h.purge(&mut idx).unwrap_err();

        assert_eq!(idx.stats().unwrap().notes, 0);
    }

    #[test]
    fn what_a_purge_cannot_delete_stays_queued_and_the_rest_goes() {
        let h = home();
        let mut idx = h.index();
        h.put("chat/day.md");
        h.put("mine.md");
        for path in ["", "../elsewhere/kept.md", "chat/day.md"] {
            h.queue(path);
        }

        let said = format!("{:#}", h.purge(&mut idx).unwrap_err());

        // The daemon's log gets this, so it names no file.
        assert!(!said.contains("kept.md"), "{said}");
        assert!(said.contains("it tries again"), "{said}");
        assert!(h.vault.root.join("mine.md").exists());
        assert!(!h.vault.root.join("chat/day.md").exists());
        assert_eq!(h.queued(), ["", "../elsewhere/kept.md"]);
    }

    /// A folder is never taken with what is in it: where a queued file was, a folder is not brain's
    /// to delete, and a folder queued for removal goes only when it is empty.
    #[test]
    fn a_purge_takes_no_folder_with_what_is_in_it() {
        let h = home();
        let mut idx = h.index();
        h.put("chat/day.md/mine.md");
        h.put("chat/theirs.md");
        h.queue("chat/day.md");
        h.sql()
            .execute(
                "INSERT INTO wa_purge_dirs(vault, path) VALUES (?1, 'chat')",
                [h.vault_id().as_str()],
            )
            .unwrap();

        h.purge(&mut idx).unwrap();

        assert!(h.vault.root.join("chat/day.md/mine.md").exists());
        assert!(h.vault.root.join("chat/theirs.md").exists());
        assert!(h.queued().is_empty());
        let owed: i64 = h
            .sql()
            .query_row("SELECT count(*) FROM wa_purge_dirs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(owed, 0, "a folder with something in it is not owed again");
    }
}
