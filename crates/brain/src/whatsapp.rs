//! The daemon's hold on the WhatsApp link, which is served on a thread of its own, and what the
//! doors ask of it. A door grants nothing: it leaves a request in the store, and a link waits
//! for the person's yes in a window. Dropping the hold stops the service and waits for it, only
//! so long, so there is never a second connection and a stuck client never holds the daemon.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use anyhow::{Context, bail, ensure};
use brain_index::store::Store;
use brain_index::whatsapp::{WAIT, WaRequest, WaState};
use brain_note::Vault;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_whatsapp::Stop;
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::daemon::must_be_running;
use crate::out::terminal;

/// Whether a link can be asked for. Not until brain stores what a linked device is sent:
/// WhatsApp is told it arrived, and does not send it again.
const READY: bool = false;
const NOT_READY: &str =
    "linking WhatsApp is not ready in this version of brain; nothing was linked";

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
}

/// Does what was asked and says what came of it.
pub fn act(dirs: &Dirs, action: Action, now: Timestamp) -> anyhow::Result<String> {
    let config = Config::load(dirs)?;
    match action {
        Action::Link => {
            ensure!(READY, NOT_READY);
            request_link(dirs, &Vault::open(&config.vault)?, now)
        }
        Action::Status => {
            Ok(status(dirs, now)?.unwrap_or_else(|| "WhatsApp: not linked".to_string()))
        }
        Action::Unlink => unlink(dirs, now),
        // No chat is written to a note yet, so no day of one can be stopped.
        Action::Resume => Ok("no chat day is stopped, so there is nothing to resume".to_string()),
    }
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
    // A new request takes the older one's place, and an unlink must not be lost.
    ensure!(
        account
            .as_ref()
            .is_none_or(|a| a.request != Some(WaRequest::Unlink)),
        "brain is still unlinking WhatsApp; ask to link again once it has"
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

/// Asks the daemon to unlink. It takes away only, so no window asks again.
fn unlink(dirs: &Dirs, now: Timestamp) -> anyhow::Result<String> {
    let store = Store::open(&dirs.data)?;
    // An unlinked account with nothing asked of it has nothing to take away.
    let Some(account) = store
        .wa_account()?
        .filter(|a| a.state != WaState::Unlinked || a.request.is_some())
    else {
        return Ok("WhatsApp is not linked".to_string());
    };
    must_be_running(dirs)?;
    store.wa_request(&account.vault, WaRequest::Unlink, now)?;
    Ok("brain is unlinking WhatsApp; your notes stay".to_string())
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
        (_, WaState::Linked) if account.reviewed => format!("linked{tail}"),
        (_, WaState::Linked) => format!(
            "linked{tail}; nothing becomes a note until you choose which chats to keep out: ask \
             to link WhatsApp again to open that window"
        ),
        (Some(WaRequest::Link), _) => {
            "waiting for your answer in the window on your screen".to_string()
        }
        (None, WaState::Linking) => {
            "linking; scan the code in the window on your screen".to_string()
        }
        (None, WaState::Attention) => "stopped".to_string(),
        (None, WaState::Unlinked) => "not linked".to_string(),
    };
    let mut lines = vec![format!("WhatsApp: {stands}")];
    lines.extend(store.wa_said()?);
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
    spawn(move |stop| brain_whatsapp::run_live(data, root, stop, said))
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
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use brain_index::db::{self, Durability};
    use brain_index::files;
    use brain_index::store::MIGRATIONS;
    use brain_platform::fs::Lock;

    use super::*;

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
    struct Home {
        dirs: Dirs,
        vault: Vault,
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

    fn home() -> Home {
        home_with(true)
    }

    impl Home {
        fn daemon(&self) -> Lock {
            Lock::acquire(&self.dirs.data.join(files::WRITER_LOCK)).unwrap()
        }

        fn store(&self) -> Store {
            Store::open(&self.dirs.data).unwrap()
        }

        fn vault_id(&self) -> String {
            self.store().vault_id(&self.vault.root).unwrap().unwrap()
        }

        /// An account of `vault` that is linked, with nothing asked of it.
        fn linked(&self, vault: &str) {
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
        h.store().wa_review(&[]).unwrap();
        assert_eq!(h.ask().unwrap(), "WhatsApp is already linked");
        assert_eq!(h.request(), None);
        // One that stopped is linked again through the window.
        h.store().wa_set_state(WaState::Attention).unwrap();
        assert!(h.ask().unwrap().starts_with("waiting for the window"));
        assert_eq!(h.request(), Some(WaRequest::Link));
    }

    /// A no in the window drops the request there is, so a link must not take an unlink's place.
    #[test]
    fn a_link_does_not_replace_a_pending_unlink() {
        let h = home();
        if h.windowless() {
            return;
        }
        let _daemon = h.daemon();
        h.linked(&h.vault_id());
        h.store().wa_set_state(WaState::Attention).unwrap();
        h.store()
            .wa_request(&h.vault_id(), WaRequest::Unlink, Timestamp::UNIX_EPOCH)
            .unwrap();
        let said = format!("{:#}", h.ask().unwrap_err());
        assert!(said.contains("still unlinking"), "{said}");
        assert_eq!(h.request(), Some(WaRequest::Unlink));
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
}
