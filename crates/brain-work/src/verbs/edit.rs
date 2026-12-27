//! Changing what a node says while it is queued.

use brain_index::records::{WriteError, Writer};

use super::{Claim, Outcome, set};
use crate::store::Work;

/// Changes to a queued node. Omitted fields keep their values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refresh<'a> {
    pub title: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub done_check: Option<&'a str>,
    pub due: Option<i64>,
}

pub(super) fn checked_title(title: &str) -> Result<&str, WriteError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(WriteError::Refused("a node has a title".into()));
    }
    Ok(title)
}

/// Updates a queued node in place, without recording a state change.
pub fn refresh(
    work: &mut Work,
    writer: Writer,
    now_ms: i64,
    id: &str,
    expect_version: i64,
    fields: Refresh,
) -> Result<Outcome, WriteError> {
    if fields == Refresh::default() {
        return Err(WriteError::Refused(
            "give a title, owner, done check or due date".into(),
        ));
    }
    let title = fields.title.map(checked_title).transpose()?;
    set(
        work,
        writer,
        now_ms,
        "refresh",
        id,
        expect_version,
        |node| {
            if let Some(title) = title {
                node["title"] = title.into();
            }
            if let Some(due) = fields.due {
                node["due"] = due.into();
            }
            Claim {
                owner: fields.owner,
                done_check: fields.done_check,
                ..Claim::default()
            }
            .put(node);
        },
    )
}
