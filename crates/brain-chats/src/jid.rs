//! WhatsApp's ids for chats and people, and the pairs of ids that name one person.

use rusqlite::{Connection, OptionalExtension};

pub(crate) const PHONE: &str = "@s.whatsapp.net";
pub(crate) const LID: &str = "@lid";
const GROUP: &str = "@g.us";

/// The servers brain keeps, each with the one it is kept under: a hosted id is the same person's
/// phone or LID.
const SERVERS: [(&str, &str); 5] = [
    (PHONE, PHONE),
    ("@hosted", PHONE),
    (LID, LID),
    ("@hosted.lid", LID),
    (GROUP, GROUP),
];

/// An id lowercased, without its `:device` part and under the server brain keeps it by.
/// Broadcasts, newsletters and anything else are not chats or people.
pub(crate) fn normalise(raw: &str) -> Option<String> {
    let raw = raw.trim().to_lowercase();
    SERVERS.iter().find_map(|(server, kept)| {
        let user = raw.strip_suffix(server)?.split(':').next()?;
        (!user.is_empty()).then(|| format!("{user}{kept}"))
    })
}

pub(crate) fn is_group(jid: &str) -> bool {
    jid.ends_with(GROUP)
}

/// The suffix of a normalised id.
pub(crate) fn kind(jid: &str) -> &'static str {
    [PHONE, LID, GROUP]
        .into_iter()
        .find(|suffix| jid.ends_with(suffix))
        .unwrap_or("")
}

/// The `chats` column a normalised id lives in.
pub(crate) fn column(jid: &str) -> &'static str {
    if jid.ends_with(LID) {
        "lid_jid"
    } else {
        "pn_jid"
    }
}

/// The other id of a known pair: a LID's phone id, or a phone's LID.
pub(crate) fn counterpart(conn: &Connection, jid: &str) -> rusqlite::Result<Option<String>> {
    let sql = if jid.ends_with(LID) {
        "SELECT phone FROM lid_phones WHERE lid = ?1"
    } else {
        "SELECT lid FROM lid_phones WHERE phone = ?1"
    };
    conn.query_row(sql, [jid], |r| r.get(0)).optional()
}

/// Whether two ids name one person, as far as is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    Same,
    Other,
    /// One is a phone and one a LID, and neither has a known pair.
    Unknown,
}

pub(crate) fn who(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<Who> {
    let (Some(a), Some(b)) = (normalise(a), normalise(b)) else {
        return Ok(Who::Other);
    };
    let paired = counterpart(conn, &a)?;
    if a == b || paired.as_ref() == Some(&b) {
        return Ok(Who::Same);
    }
    if kind(&a) == kind(&b) || paired.is_some() || counterpart(conn, &b)?.is_some() {
        return Ok(Who::Other);
    }
    Ok(Who::Unknown)
}

/// The id a person's words are kept under: the LID when it is known, which stays theirs when
/// the number does not.
pub(crate) fn person(conn: &Connection, raw: &str) -> rusqlite::Result<String> {
    let id = normalise(raw).unwrap_or_else(|| raw.to_owned());
    if id.ends_with(PHONE)
        && let Some(lid) = counterpart(conn, &id)?
    {
        return Ok(lid);
    }
    Ok(id)
}
