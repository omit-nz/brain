//! What a command that changes a node takes.

use brain_work::verbs::{Claim, Refresh};
use clap::{ArgGroup, Args};
use jiff::tz::TimeZone;

use super::date;

/// The node a change is made to, at the version its caller read.
#[derive(Args)]
pub(crate) struct On {
    pub(super) node: String,
    #[arg(long)]
    pub(super) version: i64,
}

#[derive(Args)]
pub(crate) struct ClaimArgs {
    #[arg(long)]
    owner: Option<String>,
    /// What the work touches: a quote, an account, a document, a folder.
    #[arg(long)]
    target: Option<String>,
    /// A date set outside the graph, never a made-up one.
    #[arg(long)]
    target_date: Option<String>,
    #[arg(long)]
    done_check: Option<String>,
}

impl ClaimArgs {
    pub(super) fn claim<'a>(&'a self, tz: &TimeZone) -> anyhow::Result<Claim<'a>> {
        Ok(Claim {
            owner: self.owner.as_deref(),
            target: self.target.as_deref(),
            target_date: date(self.target_date.as_deref(), tz)?,
            done_check: self.done_check.as_deref(),
        })
    }
}

#[derive(Args)]
#[command(group(ArgGroup::new("fields").required(true).multiple(true)
    .args(["title", "owner", "done_check", "due"])))]
pub(crate) struct RefreshArgs {
    #[command(flatten)]
    pub(super) on: On,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    owner: Option<String>,
    /// Pass an empty string to clear the check for parked work.
    #[arg(long)]
    done_check: Option<String>,
    /// A hard date owed, as for add.
    #[arg(long)]
    due: Option<String>,
}

impl RefreshArgs {
    pub(super) fn fields<'a>(&'a self, tz: &TimeZone) -> anyhow::Result<Refresh<'a>> {
        Ok(Refresh {
            title: self.title.as_deref(),
            owner: self.owner.as_deref(),
            done_check: self.done_check.as_deref(),
            due: date(self.due.as_deref(), tz)?,
        })
    }
}
