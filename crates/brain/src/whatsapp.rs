//! The daemon's hold on the WhatsApp client, which runs on a thread of its own. Dropping the
//! hold stops the client and waits for it, only so long, so there is never a second connection
//! and a stuck client never holds the daemon.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use brain_index::store::Store;
use brain_index::whatsapp::WAIT;
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use brain_whatsapp::{Ended, Stop, Why};

use crate::out::terminal;

/// The longest a drop waits for the client to end: past a store write that waits its whole time
/// for another writer.
const PATIENCE: Duration = WAIT.saturating_add(Duration::from_secs(10));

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

/// Starts the client where the store's WhatsApp account belongs to `vault`. The client itself
/// ends at once for an account that wants no connection.
pub fn start(dirs: &Dirs, vault: &Vault) -> anyhow::Result<Option<Client>> {
    let store = Store::open(&dirs.data)?;
    let Some(account) = store.wa_account()? else {
        return Ok(None);
    };
    if store.vault_id(&vault.root)? != Some(account.vault) {
        return Ok(None);
    }
    let data = dirs.data.clone();
    Ok(Some(spawn(move |stop| {
        brain_whatsapp::run_live(data, stop)
    })))
}

fn spawn(run: impl FnOnce(Stop) -> anyhow::Result<Ended> + Send + 'static) -> Client {
    let stop = Stop::default();
    let asked = stop.clone();
    let (running, ended) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _running = running;
        if let Some(line) = said(run(asked)) {
            eprintln!("{}", terminal(&format!("whatsapp: {line}")));
        }
    });
    Client {
        stop,
        ended,
        patience: PATIENCE,
    }
}

/// What is said of how the client ended, where there is anything to say.
fn said(ended: anyhow::Result<Ended>) -> Option<String> {
    let line = match ended {
        Ok(Ended::Stopped | Ended::NotLinked) => return None,
        Ok(Ended::NeedsLink) => "this computer has no session; link it again".into(),
        Ok(Ended::LoggedOut) => "the phone unlinked this computer; link it again".into(),
        Ok(Ended::NotPaired) => "linking did not finish".into(),
        Ok(Ended::Attention(why)) => {
            let why = match why {
                Why::Replaced => "another client took this one's place".into(),
                Why::UserAgent => "WhatsApp refused what brain says it is".into(),
                Why::Outdated => "WhatsApp no longer takes this version".into(),
                Why::Locked => "WhatsApp locked the account".into(),
                Why::Refused(Some(code)) => format!("WhatsApp refused the connection, {code}"),
                Why::Refused(None) => "WhatsApp ended the connection".into(),
            };
            format!("stopped: {why}; link it again")
        }
        Err(e) => format!("{e:#}"),
    };
    Some(line)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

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
            Ok(Ended::Stopped)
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
            Ok(Ended::Stopped)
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

    #[test]
    fn every_ending_a_person_must_act_on_is_said() {
        let again = |why: &str| Some(format!("stopped: {why}; link it again"));
        for (ended, line) in [
            (Ended::Stopped, None),
            (Ended::NotLinked, None),
            (
                Ended::NeedsLink,
                Some("this computer has no session; link it again".to_owned()),
            ),
            (
                Ended::LoggedOut,
                Some("the phone unlinked this computer; link it again".to_owned()),
            ),
            (Ended::NotPaired, Some("linking did not finish".to_owned())),
            (
                Ended::Attention(Why::Replaced),
                again("another client took this one's place"),
            ),
            (
                Ended::Attention(Why::UserAgent),
                again("WhatsApp refused what brain says it is"),
            ),
            (
                Ended::Attention(Why::Outdated),
                again("WhatsApp no longer takes this version"),
            ),
            (
                Ended::Attention(Why::Locked),
                again("WhatsApp locked the account"),
            ),
            (
                Ended::Attention(Why::Refused(Some(418))),
                again("WhatsApp refused the connection, 418"),
            ),
            (
                Ended::Attention(Why::Refused(None)),
                again("WhatsApp ended the connection"),
            ),
        ] {
            assert_eq!(said(Ok(ended)), line);
        }
        let failed = anyhow::anyhow!("the disk is full").context("saving the session");
        assert_eq!(
            said(Err(failed)),
            Some("saving the session: the disk is full".to_owned())
        );
    }
}
