//! `team_sync`: the one tool and its commands for team sync. Every action that sends or writes
//! leaves a request the daemon asks about in a window; no code, kit, invite or ticket is an
//! argument or a reply. Built only with the `team-sync` feature.

use anyhow::Result;
use brain_platform::dirs::Dirs;
use schemars::JsonSchema;
use serde::Deserialize;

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
