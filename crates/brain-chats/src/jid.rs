//! WhatsApp's ids for chats and people, and the pairs of ids that name one person.

use rusqlite::{Connection, OptionalExtension};

pub(crate) const PHONE: &str = "@s.whatsapp.net";
pub(crate) const LID: &str = "@lid";
const GROUP: &str = "@g.us";

/// An id lowercased and without its `:device` part. Broadcasts, newsletters and anything else
/// are not chats.
pub(crate) fn normalise(raw: &str) -> Option<String> {
    let raw = raw.trim().to_lowercase();
    [PHONE, LID, GROUP].iter().find_map(|suffix| {
        let user = raw.strip_suffix(suffix)?.split(':').next()?;
        (!user.is_empty()).then(|| format!("{user}{suffix}"))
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

/// Whether two ids name one person.
pub(crate) fn same(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<bool> {
    let (Some(a), Some(b)) = (normalise(a), normalise(b)) else {
        return Ok(false);
    };
    Ok(a == b || counterpart(conn, &a)?.as_ref() == Some(&b))
}
