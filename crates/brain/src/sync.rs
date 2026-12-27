//! `team_sync`: the one tool and its commands for team sync. Every action that sends or writes
//! leaves a request the daemon asks about in a window; no code, kit, invite or ticket is an
//! argument or a reply. `Net` is what the daemon reads this computer's team through. Built only
//! with the `team-sync` feature.

use std::io;
use std::path::PathBuf;

use anyhow::{Context, Result};
use brain_platform::dirs::Dirs;
use brain_sync::keys::{KEYS_ITEM, TICKET_ITEM};
use brain_sync::{Access, Keys, Secrets, SystemSecrets};
use schemars::JsonSchema;
use serde::Deserialize;
use zeroize::Zeroizing;

/// What `team_sync` is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Invite,
    Join,
    Approve,
    Share,
    Accept,
    Ticket,
    Reset,
    Off,
    On,
    Leave,
    Status,
    /// Removes a person from a folder, or a computer from the team (Task 14).
    Remove,
    /// Adds a second owner (Task 16).
    SecondOwner,
    /// The second yes to a change another owner proposed (Task 16).
    ApproveChange,
    Recover,
    Veto,
    /// Takes back a change this owner proposed (Task 16).
    WithdrawChange,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TeamSync {
    pub action: Action,
    /// The folder, as `share::resolve` spells it.
    pub folder: Option<String>,
    /// The people a folder is shared with.
    pub people: Option<Vec<String>>,
}

/// Does what `args` asks, and says what happened.
pub fn team_sync(dirs: &Dirs, args: &TeamSync) -> Result<String> {
    let _ = (dirs, args);
    todo!("Task 11")
}

/// The lines `brain status` shows of sync: each shared folder, each problem, each removal.
pub fn status_lines(dirs: &Dirs) -> Result<Vec<String>> {
    let _ = dirs;
    todo!("Task 11")
}

/// Where the daemon reads the team's keys and ticket.
pub struct Net<'a> {
    pub(crate) secrets: Box<dyn Secrets + 'a>,
    /// A test's keys name no machine, which `Keys::load` refuses.
    pub(crate) test: bool,
}

impl<'a> Net<'a> {
    /// The system's secret store. A debug build with `BRAIN_TEST_SECRETS=<folder>` reads files
    /// there instead.
    pub fn of(dirs: &'a Dirs) -> Net<'a> {
        let folder = cfg!(debug_assertions)
            .then(|| std::env::var_os("BRAIN_TEST_SECRETS"))
            .flatten();
        match folder {
            Some(folder) => Net {
                secrets: Box::new(FolderSecrets(folder.into())),
                test: true,
            },
            None => Net {
                secrets: Box::new(SystemSecrets(dirs)),
                test: false,
            },
        }
    }

    /// The keys held, or none. A seed copied from another computer is refused.
    pub fn keys(&self) -> Result<Option<Keys>> {
        if !self.test {
            return Ok(Keys::load(self.secrets.as_ref())?);
        }
        let held = self.secrets.load(KEYS_ITEM)?;
        Ok(held.map(|held| Keys::decode(&held)).transpose()?)
    }

    pub fn access(&self, keys: &Keys) -> Result<Access> {
        let held = self
            .secrets
            .load(TICKET_ITEM)?
            .context("this computer holds no ticket")?;
        Ok(Access {
            key: keys.seed.access(keys.org.0),
            ticket: String::from_utf8(held.to_vec())?,
        })
    }
}

/// A debug build's stand-in for the secret store: one file an item.
struct FolderSecrets(PathBuf);

impl Secrets for FolderSecrets {
    fn store(&self, _: &str, _: &[u8]) -> io::Result<()> {
        todo!("Task 11")
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        match std::fs::read(self.0.join(name)) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn forget(&self, _: &str) -> io::Result<()> {
        todo!("Task 11")
    }
}

#[cfg(test)]
mod folder {
    use std::path::Path;

    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    #[test]
    fn a_tests_secret_is_the_file_of_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = FolderSecrets(dir.path().into());
        assert!(secrets.load("keys").unwrap().is_none());
        write_atomic(dir.path(), Path::new("keys"), b"held", Privacy::Private).unwrap();
        let held = secrets.load("keys").unwrap().expect("there");
        assert_eq!(held.as_slice(), b"held");
        // The folder itself cannot be read as one, which is not the same as no item.
        assert!(secrets.load("").is_err());
    }
}

#[cfg(test)]
mod frozen {
    use super::*;

    #[test]
    fn team_sync_takes_an_action_and_names_no_code() {
        let args: TeamSync = serde_json::from_str(
            r#"{"action":"approve_change","folder":"clients","people":["Dana"]}"#,
        )
        .unwrap();
        assert_eq!(args.action, Action::ApproveChange);
        assert_eq!(args.people.as_deref(), Some(&["Dana".to_string()][..]));
        let _: fn(&Dirs, &TeamSync) -> Result<String> = team_sync;
        let _: fn(&Dirs) -> Result<Vec<String>> = status_lines;
    }

    #[test]
    fn an_unknown_action_is_refused() {
        assert!(serde_json::from_str::<TeamSync>(r#"{"action":"read_codes"}"#).is_err());
    }
}
