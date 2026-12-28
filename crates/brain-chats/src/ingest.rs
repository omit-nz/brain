//! The reader's events stored in order, once, a batch in one transaction with the cursor, so an
//! ack after commit never acks what was not stored. Words an edit or a delete removes leave the
//! database and its log.

use crate::jid::{self, column, counterpart, normalise, same};
use crate::merge::merge;
use brain_whatsapp_wire::proto::{Body, ChatRef, ConnState, Envelope, Event, MediaKind};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};

/// Stores `batch` and returns the cursor to ack. Envelopes at or below the cursor are replays. A
/// gap ends the batch, unless a `Lost` envelope announces it. An envelope that breaks a
/// constraint is passed over; any other failure rolls the whole batch back.
pub(crate) fn apply(conn: &Connection, batch: &[Envelope], now: i64) -> rusqlite::Result<u64> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let mut cursor = tx.query_row("SELECT cursor FROM link", [], |r| r.get::<_, i64>(0))? as u64;
    let mut removed = false;
    for e in batch {
        if e.seq <= cursor {
            continue;
        }
        let first = match e.event {
            Event::Lost { since } => since,
            _ => e.seq,
        };
        if first > cursor + 1 {
            break;
        }
        tx.execute_batch("SAVEPOINT envelope")?;
        match event(&tx, &e.event, now) {
            Ok(took) => {
                removed |= took;
                tx.execute_batch("RELEASE envelope")?;
            }
            Err(err) if err.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => {
                tx.execute_batch("ROLLBACK TO envelope; RELEASE envelope")?;
            }
            Err(err) => return Err(err),
        }
        cursor = e.seq;
    }
    tx.execute("UPDATE link SET cursor = ?1", [cursor as i64])?;
    tx.commit()?;
    if removed {
        // The log still holds the pages from before. A reader in the way leaves them for the
        // next removal or the database's own checkpoint.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    Ok(cursor)
}

/// Stores one event; returns whether it removed words.
fn event(tx: &Connection, e: &Event, now: i64) -> rusqlite::Result<bool> {
    match e {
        Event::State { state } => connection(tx, state, now)?,
        Event::Paired { jid } => {
            tx.execute("UPDATE link SET self_jid = ?1", [jid])?;
        }
        Event::Chat {
            chat,
            name,
            members,
            ..
        } => {
            for m in members.iter().flatten() {
                if let Some(alt) = &m.alt {
                    pair(tx, &m.jid, alt, now)?;
                }
            }
            let Some(id) = sight(tx, chat, now)? else {
                return Ok(false);
            };
            if let Some(name) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                tx.execute("UPDATE chats SET name = ?2 WHERE id = ?1", [&id, name])?;
            }
            if let Some(list) = members {
                tx.execute("DELETE FROM members WHERE chat_id = ?1", [&id])?;
                for m in list {
                    member(tx, &id, &m.jid, m.push_name.as_deref())?;
                }
            }
        }
        Event::Message {
            chat,
            id,
            sender,
            from_me,
            at_ms,
            push_name,
            body,
            ..
        } => {
            if let Some(alt) = &sender.alt {
                pair(tx, &sender.jid, alt, now)?;
            }
            let Some(chat) = sight(tx, chat, now)? else {
                return Ok(false);
            };
            if !from_me {
                member(tx, &chat, &sender.jid, push_name.as_deref())?;
            }
            return message(tx, &chat, id, &sender.jid, *from_me, *at_ms, body);
        }
        Event::Edit {
            chat,
            id,
            sender,
            text,
            at_ms,
        } => {
            let Some(chat) = sight(tx, chat, now)? else {
                return Ok(false);
            };
            return edit(tx, &chat, id, sender, text, *at_ms);
        }
        Event::Revoke {
            chat,
            id,
            sender,
            at_ms,
        } => {
            let Some(chat) = sight(tx, chat, now)? else {
                return Ok(false);
            };
            return revoke(tx, &chat, id, sender, *at_ms);
        }
        Event::LidPn { lid, phone } => pair(tx, lid, phone, now)?,
        Event::NumberChanged { old, new, new_lid } => {
            number_changed(tx, old, new)?;
            if let Some(lid) = new_lid {
                pair(tx, lid, new, now)?;
            }
        }
        // Not kept: search reads words. Media is not fetched, and a lost line has nothing in it.
        Event::Reaction { .. }
        | Event::Receipt { .. }
        | Event::MediaReady { .. }
        | Event::MediaFailed { .. }
        | Event::Lost { .. } => {}
    }
    Ok(false)
}

fn connection(tx: &Connection, state: &ConnState, now: i64) -> rusqlite::Result<()> {
    let (qr, progress) = match state {
        ConnState::Qr { code } => (Some(code.as_str()), None),
        ConnState::Syncing { progress } => (None, *progress),
        _ => (None, None),
    };
    tx.execute(
        "UPDATE link SET state = ?1, qr = ?2, progress = ?3",
        params![state.kind(), qr, progress],
    )?;
    match state {
        ConnState::Banned { for_ms } => {
            tx.execute(
                "UPDATE link SET banned_until = ?1",
                [now.saturating_add(*for_ms)],
            )?;
        }
        // The session is dead: the next link code is for a new one.
        ConnState::LoggedOut { .. } => {
            tx.execute("UPDATE link SET self_jid = NULL", [])?;
        }
        _ => {}
    }
    Ok(())
}

fn find(tx: &Connection, jid: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        &format!("SELECT id FROM chats WHERE {} = ?1", column(jid)),
        [jid],
        |r| r.get(0),
    )
    .optional()
}

/// The one chat `jids` name, with each id's known pair counted as named too: found, with any
/// empty id column filled; made when none holds them; or, when they name two chats, those two
/// merged. `None` when no id is one a chat has.
fn chat_for(tx: &Connection, jids: &[&str], now: i64) -> rusqlite::Result<Option<String>> {
    let mut jids: Vec<String> = jids.iter().filter_map(|j| normalise(j)).collect();
    for i in 0..jids.len() {
        if let Some(other) = counterpart(tx, &jids[i])?.filter(|o| !jids.contains(o)) {
            jids.push(other);
        }
    }
    let Some(first) = jids.first() else {
        return Ok(None);
    };
    let is_group = !first.ends_with(jid::PHONE) && !first.ends_with(jid::LID);
    let mut held: Option<String> = None;
    for jid in &jids {
        if let Some(found) = find(tx, jid)? {
            held = Some(match held {
                Some(id) if id != found => merge(tx, &id, &found)?,
                _ => found,
            });
        }
    }
    let id = match held {
        Some(id) => id,
        None => {
            let id = uuid::Uuid::now_v7().to_string();
            tx.execute(
                "INSERT INTO chats (id, is_group, created_at) VALUES (?1, ?2, ?3)",
                params![id, is_group, now],
            )?;
            id
        }
    };
    for jid in &jids {
        let col = column(jid);
        tx.execute(
            &format!("UPDATE chats SET {col} = ?2 WHERE id = ?1 AND {col} IS NULL"),
            [&id, jid],
        )?;
    }
    Ok(Some(id))
}

/// The chat an event names, made if this is its first sight.
fn sight(tx: &Connection, chat: &ChatRef, now: i64) -> rusqlite::Result<Option<String>> {
    let jids: Vec<&str> = std::iter::once(chat.jid.as_str())
        .chain(chat.alt.as_deref())
        .collect();
    chat_for(tx, &jids, now)
}

/// Keeps that a LID is a phone, whichever is named first, and makes their chats one.
fn pair(tx: &Connection, a: &str, b: &str, now: i64) -> rusqlite::Result<()> {
    let (Some(a), Some(b)) = (normalise(a), normalise(b)) else {
        return Ok(());
    };
    let (lid, phone) = if a.ends_with(jid::LID) {
        (a, b)
    } else {
        (b, a)
    };
    if !lid.ends_with(jid::LID) || !phone.ends_with(jid::PHONE) {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO lid_phones (lid, phone) VALUES (?1, ?2)
         ON CONFLICT (lid) DO UPDATE SET phone = excluded.phone",
        [&lid, &phone],
    )?;
    if find(tx, &lid)?.is_some() || find(tx, &phone)?.is_some() {
        chat_for(tx, &[&phone, &lid], now)?;
    }
    Ok(())
}

/// The chat holding the phone `old` holds `new` instead, merged with any that already did.
fn number_changed(tx: &Connection, old: &str, new: &str) -> rusqlite::Result<()> {
    let (Some(old), Some(new)) = (normalise(old), normalise(new)) else {
        return Ok(());
    };
    let Some(id) = find(tx, &old)? else {
        return Ok(());
    };
    tx.execute(
        &format!("UPDATE chats SET {} = NULL WHERE id = ?1", column(&old)),
        [&id],
    )?;
    let id = match find(tx, &new)? {
        Some(other) if other != id => merge(tx, &id, &other)?,
        _ => id,
    };
    let col = column(&new);
    tx.execute(
        &format!("UPDATE chats SET {col} = ?2 WHERE id = ?1"),
        [&id, &new],
    )?;
    tx.execute(
        "UPDATE OR REPLACE members SET jid = ?3 WHERE chat_id = ?1 AND jid = ?2",
        [&id, &old, &new],
    )?;
    Ok(())
}

/// Adds a member, or names one. A name once learned is not cleared by a list without it.
fn member(tx: &Connection, chat: &str, jid: &str, name: Option<&str>) -> rusqlite::Result<()> {
    let Some(jid) = normalise(jid) else {
        return Ok(());
    };
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    tx.execute(
        "INSERT INTO members (chat_id, jid, name) VALUES (?1, ?2, ?3)
         ON CONFLICT (chat_id, jid) DO UPDATE SET name = coalesce(excluded.name, name)",
        params![chat, jid, name],
    )?;
    Ok(())
}

/// A message's row as an edit or a delete reads it.
struct Row {
    arrived: bool,
    sender: Option<String>,
    deleted: bool,
    edited_at: Option<i64>,
}

fn row(tx: &Connection, chat: &str, id: &str) -> rusqlite::Result<Option<Row>> {
    tx.query_row(
        "SELECT arrived, sender_jid, deleted, edited_at FROM messages
         WHERE chat_id = ?1 AND wa_id = ?2",
        [chat, id],
        |r| {
            Ok(Row {
                arrived: r.get(0)?,
                sender: r.get(1)?,
                deleted: r.get(2)?,
                edited_at: r.get(3)?,
            })
        },
    )
    .optional()
}

/// Whether `by` may change `row`: only its sender.
fn may_change(tx: &Connection, row: &Row, by: &str) -> rusqlite::Result<bool> {
    match &row.sender {
        Some(sender) => same(tx, sender, by),
        None => Ok(false),
    }
}

/// Stores a new message. A replay changes nothing. An edit or a delete that came first is
/// obeyed if it was the sender's, and dropped if not.
fn message(
    tx: &Connection,
    chat: &str,
    id: &str,
    sender: &str,
    from_me: bool,
    at: i64,
    body: &Body,
) -> rusqlite::Result<bool> {
    let (kind, text) = match body {
        Body::Text { text } => ("text", Some(text.as_str())),
        Body::Voice { .. } => ("voice", None),
        Body::Media { kind, caption, .. } => (
            match kind {
                MediaKind::Image => "image",
                MediaKind::Video => "video",
                MediaKind::Document => "document",
                MediaKind::Sticker => "sticker",
            },
            caption.as_deref(),
        ),
    };
    let early = match row(tx, chat, id)? {
        Some(r) if r.arrived => return Ok(false),
        Some(r) => Some((may_change(tx, &r, sender)?, r)),
        None => None,
    };
    let (deleted, edited_at) = match &early {
        Some((true, r)) => (r.deleted, r.edited_at),
        _ => (false, None),
    };
    tx.execute(
        "INSERT INTO messages (chat_id, wa_id, arrived, sender_jid, from_me, at, kind, text)
         VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (chat_id, wa_id) DO UPDATE SET arrived = 1, sender_jid = excluded.sender_jid,
           from_me = excluded.from_me, at = excluded.at, kind = excluded.kind,
           text = CASE WHEN ?8 THEN NULL WHEN ?9 IS NULL THEN excluded.text ELSE text END,
           deleted = ?8, edited_at = ?9",
        params![
            chat,
            id,
            sender,
            from_me,
            at,
            kind,
            text.filter(|_| !deleted),
            deleted,
            edited_at
        ],
    )?;
    // A change that was not the sender's is gone from the row, its words with it.
    Ok(matches!(early, Some((false, _))))
}

fn edit(
    tx: &Connection,
    chat: &str,
    id: &str,
    by: &str,
    text: &str,
    at: i64,
) -> rusqlite::Result<bool> {
    match row(tx, chat, id)? {
        None => {
            tx.execute(
                "INSERT INTO messages (chat_id, wa_id, arrived, sender_jid, at, text, edited_at)
                 VALUES (?1, ?2, 0, ?3, ?4, ?5, ?4)",
                params![chat, id, by, at, text],
            )?;
            Ok(false)
        }
        Some(r) if r.deleted || r.edited_at.is_some_and(|was| was >= at) => Ok(false),
        Some(r) if !may_change(tx, &r, by)? => Ok(false),
        Some(_) => {
            tx.execute(
                "UPDATE messages SET text = ?3, edited_at = ?4 WHERE chat_id = ?1 AND wa_id = ?2",
                params![chat, id, text, at],
            )?;
            Ok(true)
        }
    }
}

/// A delete for everyone. The words go.
fn revoke(tx: &Connection, chat: &str, id: &str, by: &str, at: i64) -> rusqlite::Result<bool> {
    match row(tx, chat, id)? {
        None => {
            tx.execute(
                "INSERT INTO messages (chat_id, wa_id, arrived, sender_jid, at, deleted)
                 VALUES (?1, ?2, 0, ?3, ?4, 1)",
                params![chat, id, by, at],
            )?;
            Ok(false)
        }
        Some(r) if r.deleted || !may_change(tx, &r, by)? => Ok(false),
        Some(_) => {
            tx.execute(
                "UPDATE messages SET deleted = 1, text = NULL WHERE chat_id = ?1 AND wa_id = ?2",
                [chat, id],
            )?;
            Ok(true)
        }
    }
}
