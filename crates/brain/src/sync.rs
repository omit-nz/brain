//! `team_sync`: the one tool and its commands for team sync. Every action that sends or writes
//! leaves a request the daemon asks about in a window (`sync_asks`); no code, kit, invite or ticket
//! is an argument or a reply. Built only with the `team-sync` feature.

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use brain_index::files;
use brain_index::store::Store;
use brain_note::Vault;
use brain_note::sharing::named_private;
use brain_platform::dialog;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, remove, write_atomic};
use brain_seal::codes::hides;
use brain_sync::keys::{KEYS_ITEM, TICKET_ITEM};
use brain_sync::{Access, Keys, Secrets, State, Transport};
use brain_wire::Id;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::config::Config;
use crate::share;
use crate::sync_asks::{self, Request};

/// What `team_sync` is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// Makes a member an owner.
    SecondOwner,
    /// Takes an owner's role from a person, who stays a member. It takes the recovery kit.
    Demote,
    /// Uses the recovery kit: to win a team back on a new computer, or on an owner's to replace the
    /// kit, take an owner's lost computer out, or finish either.
    Recover,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TeamSync {
    pub action: Action,
    /// The folder, as `share::resolve` spells it.
    pub folder: Option<String>,
    /// The people a folder is shared with.
    pub people: Option<Vec<String>>,
}

/// What a person is told once a request is left. It names no code.
pub const ASKED: &str = "brain is asking in a window on this person's screen, and nothing is sent until they say yes there.";
/// The same where no window can open, or no daemon runs to open it.
pub const AT_A_TERMINAL: &str = "nothing is sent until this person says yes: ask them to run `brain sync answer` in a terminal, which asks them there.";

/// Said while a team has one owner.
pub const ONE_OWNER: &str = "It has one owner: if that person's computer is lost, winning the team back takes 72 hours, so add a second owner";

/// Does what `args` asks, and says what happened.
pub fn team_sync(dirs: &Dirs, args: &TeamSync) -> Result<String> {
    let request = match args.action {
        Action::Status => {
            let mut lines = status_lines(dirs)?;
            if !db(dirs).try_exists()? {
                lines.insert(0, "This computer is in no team.".into());
            }
            return Ok(lines.join("\n"));
        }
        // Off stops sending, which needs no yes; on starts it again, which does.
        Action::Off => {
            let db = db(dirs);
            ensure!(db.try_exists()?, "this computer is in no team");
            State::open(&db)?.set_off(true)?;
            return Ok(
                "Team sync is off. Every file stays where it is; turn it on to sync again.".into(),
            );
        }
        Action::On => {
            ensure!(db(dirs).try_exists()?, "this computer is in no team");
            Request::On
        }
        Action::Create => Request::Create,
        Action::Invite => Request::Invite,
        Action::Join => Request::Join,
        Action::Approve => Request::Approve,
        Action::Accept => Request::Accept,
        Action::Ticket => Request::Ticket,
        Action::Leave => Request::Leave,
        Action::Share => {
            let typed = args.folder.as_deref().context("name the folder to share")?;
            let people = args.people.clone().unwrap_or_default();
            let folder = shareable(dirs, typed)?;
            Request::Share { folder, people }
        }
        Action::Reset => {
            let typed = args.folder.as_deref().context("name the folder to reset")?;
            Request::Reset {
                folder: typed.trim_matches('/').to_string(),
            }
        }
        Action::SecondOwner => {
            ensure!(db(dirs).try_exists()?, "this computer is in no team");
            Request::SecondOwner
        }
        Action::Demote => {
            ensure!(db(dirs).try_exists()?, "this computer is in no team");
            Request::Demote
        }
        Action::Recover => Request::Recover,
        Action::Remove => bail!("this team sync action is not built yet"),
    };
    sync_asks::check(&request)?;
    sync_asks::leave(dirs, &request)?;
    Ok(match dialog::can_ask() && crate::daemon::running(dirs) {
        true => ASKED,
        false => AT_A_TERMINAL,
    }
    .into())
}

/// The lines `brain status` shows of sync: each shared folder, each problem, each removal. A
/// computer in no team, with no request waiting, has none. It reads no secret and sends nothing.
pub fn status_lines(dirs: &Dirs) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let db = db(dirs);
    if db.try_exists()? {
        let state = State::open(&db)?;
        if state.is_off()? {
            lines.push("Team sync is off; every file stays where it is.".into());
        }
        for (log, path) in state.folders()? {
            // Quoted and escaped: a teammate chose its name.
            let mut line = format!("Synced folder: {:?}", path.display().to_string());
            if let Some(n) = state.stopped(log)? {
                line += &format!(" (stopped after {n} refusals; the reset action starts it again)");
            }
            lines.push(line);
        }
        if lines.is_empty() {
            lines.push("In a team, with no folder synced yet.".into());
        }
        lines.extend(team_lines(&state)?);
    }
    for (_, request) in sync_asks::waiting(dirs)? {
        lines.push(format!(
            "A team sync request waits for an answer in a window: {}.",
            request.word()
        ));
    }
    if let Some(said) = sync_asks::last_result(dirs) {
        lines.push(format!("Last team sync answer: {said}."));
    }
    Ok(lines)
}

/// What `status` says of the team itself, as the last pass read it.
fn team_lines(state: &State) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if state.owners()? == Some(1) {
        lines.push(format!("The team: {ONE_OWNER}."));
    }
    match state.kept_owners()? {
        0 => {}
        kept => lines.push(format!("{}.", crate::sync_kit::relay_kept(kept))),
    }
    if let Some(release_ms) = state.release_ms()? {
        lines.push(format!(
            "Someone is recovering this team with its recovery kit, which {}. If no owner did, an \
             owner ends it now with the recover action.",
            crate::sync_kit::waits(release_ms)
        ));
    }
    if state.recovering()? {
        lines.push(
            "A recovery begun here is unfinished: the recover action finishes it, with both \
             recovery kits."
                .into(),
        );
    }
    for log in state.waiting_for_kit()? {
        let what = match state.folder(log)? {
            Some(path) => format!("The folder {:?}", path.display().to_string()),
            None => "Part of the team".into(),
        };
        lines.push(format!(
            "{what} waits for a change that takes the recovery kit: the recover action finishes \
             it. Keep both kits until then."
        ));
    }
    Ok(lines)
}

/// Where this computer's sync state is.
pub fn db(dirs: &Dirs) -> PathBuf {
    dirs.data.join(files::SYNC)
}

/// The folder `typed` names, relative to the vault, when it can be shared: a folder of the vault
/// that `share::resolve` takes, not the whole vault, and neither inside, around nor the same as a
/// synced folder.
pub(crate) fn shareable(dirs: &Dirs, typed: &str) -> Result<String> {
    let vault = Vault::open(&Config::load(dirs)?.vault)?;
    let store = Store::open(&dirs.data)?;
    let save = match store.vault_id(&vault.root)? {
        Some(id) => store.save_folder(&id)?,
        None => vault.layout.inbox.clone(),
    };
    let folder = share::resolve(&vault, &save, typed)?;
    ensure!(
        !folder.is_empty(),
        "a team shares one folder, not the whole notes folder"
    );
    safe_name(&vault, folder.rsplit('/').next().unwrap_or(&folder))?;
    let db = db(dirs);
    if db.try_exists()? {
        not_overlapping(&State::open(&db)?, &vault.root.join(&folder))?;
    }
    Ok(folder)
}

/// Refuses `path` when it is, holds or sits inside a synced folder.
pub fn not_overlapping(state: &State, path: &Path) -> Result<()> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    for (_, folder) in state.folders()? {
        let folder = folder.canonicalize().unwrap_or(folder);
        if path.starts_with(&folder) || folder.starts_with(&path) {
            bail!(
                "{} is, holds or sits inside the synced folder {}",
                path.display(),
                folder.display()
            );
        }
    }
    Ok(())
}

/// `name` when it is one safe folder name: one component with a letter or number in it, no
/// parent step, nothing hidden or never synced, no character that changes how a line reads, and
/// not a private, inbox, memory or archive folder.
pub fn safe_name<'a>(vault: &Vault, name: &'a str) -> Result<&'a str> {
    let refused = || anyhow::anyhow!("{name:?} is not a folder name brain will sync");
    let one = !name.is_empty()
        && !name.starts_with(['.', '_'])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(hides)
        && name.chars().any(char::is_alphanumeric)
        && name.trim() == name
        && name.len() <= 255;
    ensure!(one, refused());
    ensure!(
        !named_private(&Path::new(name).join("note.md")),
        "{name:?} is always private"
    );
    let layout = &vault.layout;
    for kept in [
        &layout.memory,
        &layout.archive,
        &layout.private,
        &layout.inbox,
    ] {
        let first = kept.components().next().map(|c| c.as_os_str());
        ensure!(
            !first.is_some_and(|f| f.eq_ignore_ascii_case(name)),
            refused()
        );
    }
    Ok(name)
}

/// A path for a new folder named `name` in `parent` that does not exist yet: `name`, else
/// `name 2`, `name 3` and on. A received folder never takes in notes already there.
pub fn fresh_path(parent: &Path, name: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let candidate = match n {
            1 => parent.join(name),
            n => parent.join(format!("{name} {n}")),
        };
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// The log synced into `path`, and the folder as `sync.db` holds it.
pub fn log_of(state: &State, path: &Path) -> Result<Option<(Id, PathBuf)>> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    Ok(state
        .folders()?
        .into_iter()
        .find(|(_, folder)| folder.canonicalize().unwrap_or_else(|_| folder.clone()) == path))
}

/// This computer's name, as the team shows it.
pub fn computer_name() -> String {
    let named = std::env::var("COMPUTERNAME").ok().or_else(|| {
        let out = std::process::Command::new("hostname").output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    });
    named
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

/// What the windows reach the network and the secret store through.
pub struct Net {
    secrets: Box<dyn Secrets>,
    test: bool,
}

impl Net {
    /// The system's secret store and the relay over HTTPS. A debug build with
    /// `BRAIN_TEST_SECRETS=<folder>` keeps secrets as files there instead.
    pub fn of(dirs: &Dirs) -> Net {
        let folder = cfg!(debug_assertions)
            .then(|| std::env::var_os("BRAIN_TEST_SECRETS"))
            .flatten();
        match folder {
            Some(folder) => Net {
                secrets: Box::new(FolderSecrets(folder.into())),
                test: true,
            },
            None => Net {
                secrets: Box::new(PlatformSecrets(dirs.clone())),
                test: false,
            },
        }
    }

    pub fn secrets(&self) -> &dyn Secrets {
        self.secrets.as_ref()
    }

    /// The keys held, or none. A seed copied from another computer is refused.
    pub fn keys(&self) -> Result<Option<Keys>> {
        // A test's machine is fixed, which `Keys::load` cannot be told.
        if !self.test {
            return Ok(Keys::load(self.secrets())?);
        }
        let held = self.secrets.load(KEYS_ITEM)?;
        Ok(held.map(|held| Keys::decode(&held)).transpose()?)
    }

    pub fn save_keys(&self, keys: &Keys) -> Result<()> {
        Ok(keys.save(self.secrets())?)
    }

    /// Forgets the ticket, then the keys.
    pub fn forget_keys(&self) -> Result<()> {
        Ok(Keys::forget(self.secrets())?)
    }

    pub fn transport(&self, relay: &str) -> Result<Box<dyn Transport>> {
        Ok(Box::new(crate::sync_http::Https::new(relay)?))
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

    /// A hash of this machine's id; a test's is fixed.
    pub fn machine(&self) -> [u8; 32] {
        match self.test {
            true => [0; 32],
            false => brain_platform::secret::machine_hash(),
        }
    }
}

/// The system's secret store.
struct PlatformSecrets(Dirs);

impl Secrets for PlatformSecrets {
    fn store(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        brain_platform::secret::store(&self.0, name, secret)
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        brain_platform::secret::load(&self.0, name)
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        brain_platform::secret::forget(&self.0, name)
    }
}

/// A debug build's stand-in for the secret store: one file an item.
struct FolderSecrets(PathBuf);

impl Secrets for FolderSecrets {
    fn store(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        write_atomic(&self.0, Path::new(name), secret, Privacy::Private)
    }

    fn load(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        match std::fs::read(self.0.join(name)) {
            Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn forget(&self, name: &str) -> io::Result<()> {
        remove(&self.0.join(name))
    }
}

#[cfg(test)]
mod frozen {
    use super::*;

    #[test]
    fn team_sync_takes_an_action_and_names_no_code() {
        let args: TeamSync = serde_json::from_str(
            r#"{"action":"second_owner","folder":"clients","people":["Dana"]}"#,
        )
        .unwrap();
        assert_eq!(args.action, Action::SecondOwner);
        assert_eq!(args.people.as_deref(), Some(&["Dana".to_string()][..]));
        let _: fn(&Dirs, &TeamSync) -> Result<String> = team_sync;
        let _: fn(&Dirs) -> Result<Vec<String>> = status_lines;
    }

    #[test]
    fn an_unknown_action_is_refused() {
        assert!(serde_json::from_str::<TeamSync>(r#"{"action":"read_codes"}"#).is_err());
    }
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::create_dir_private;

    use super::*;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        (dir, vault)
    }

    #[test]
    fn a_folder_name_with_a_parent_step_or_named_private_is_refused() {
        let (_dir, vault) = vault();
        for bad in [
            "..",
            ".",
            "",
            "a/b",
            "a\\b",
            "../x",
            ".hidden",
            "private",
            "Private",
            "inbox",
            "0-inbox",
            " lead",
            "tab\there",
            "Plans\u{2029}Press Accept",
            "Pl\u{ad}ans",
            "_drafts",
            "---",
            "c:",
        ] {
            assert!(safe_name(&vault, bad).is_err(), "{bad:?}");
        }
        for layout in [&vault.layout.memory, &vault.layout.archive] {
            let name = layout.to_string_lossy().into_owned();
            assert!(safe_name(&vault, &name).is_err(), "{name:?}");
        }
        assert_eq!(safe_name(&vault, "Plans").unwrap(), "Plans");
    }

    #[test]
    fn a_received_folder_never_takes_in_notes_already_there() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(fresh_path(dir.path(), "Plans"), dir.path().join("Plans"));
        create_dir_private(&dir.path().join("Plans")).unwrap();
        write_atomic(
            dir.path(),
            Path::new("Plans 2"),
            b"a file",
            Privacy::Private,
        )
        .unwrap();
        assert_eq!(fresh_path(dir.path(), "Plans"), dir.path().join("Plans 3"));
    }

    #[test]
    fn a_nested_or_overlapping_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(&dir.path().join("sync.db")).unwrap();
        let synced = dir.path().join("plans");
        create_dir_private(&synced.join("inner")).unwrap();
        state.set_folder(Id([1; 16]), &synced).unwrap();
        for path in [
            synced.join("inner"),
            dir.path().to_path_buf(),
            synced.clone(),
        ] {
            assert!(not_overlapping(&state, &path).is_err(), "{path:?}");
        }
        assert!(not_overlapping(&state, &dir.path().join("other")).is_ok());
        assert_eq!(log_of(&state, &synced).unwrap().unwrap().0, Id([1; 16]));
    }
}
