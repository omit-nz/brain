//! The reader's events stored in order, once, a batch in one transaction with the cursor, so an
//! ack after commit never acks what was not stored. Words an edit or a delete removes leave the
//! database and its log.

use crate::jid::{self, Who, column, counterpart, normalise, person, who};
use crate::merge::merge;
use brain_index::db;
use brain_whatsapp_wire::proto::{Body, ChatRef, ConnState, Envelope, Event, MediaKind};
use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::time::Duration;

/// Stores `batch` and returns the cursor to ack. Envelopes at or below the cursor are replays. A
/// gap ends the batch, unless a `Lost` envelope announces it. An envelope that breaks a
/// constraint is passed over; any other failure rolls the whole batch back.
pub(crate) fn apply(conn: &Connection, batch: &[Envelope], now: i64) -> rusqlite::Result<u64> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let mut cursor = tx.query_row("SELECT cursor FROM link", [], |r| r.get::<_, i64>(0))? as u64;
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
            Ok(()) => {
                tx.execute_batch("RELEASE envelope")?;
            }
            Err(err) if err.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => {
                tx.execute_batch("ROLLBACK TO envelope; RELEASE envelope")?;
                // Its number and kind only: the log never holds what was said.
                eprintln!(
                    "brain: chat event {} ({}) was passed over",
                    e.seq,
                    kind(&e.event)
                );
            }
            Err(err) => return Err(err),
        }
        cursor = e.seq;
    }
    tx.execute("UPDATE link SET cursor = ?1", [cursor as i64])?;
    tx.commit()?;
    scrub(conn, vacuum);
    Ok(cursor)
}

/// Rewrites the database and empties its log, so removed words are in neither: SQLite keeps old
/// copies in the unused space of a page. A reader in the way, or a failure, leaves the mark for
/// the next try: the batch is stored either way. The log is emptied even when the rewrite failed,
/// as on a full disk, since it holds older copies of its own.
///
/// With a reader in the way nothing is rewritten, since each rewrite would add the whole database
/// to a log that can't be emptied. The mark stays too when another connection wrote meanwhile:
/// what it removed may have come after the rewrite.
pub(crate) fn scrub(conn: &Connection, vacuum: impl FnOnce(&Connection) -> rusqlite::Result<()>) {
    let version = || conn.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0));
    let Ok(before) = version() else {
        return;
    };
    let due = conn.query_row("SELECT scrub FROM link", [], |r| r.get::<_, bool>(0));
    if !matches!(due, Ok(true)) || !emptied_at_once(conn) {
        return;
    }
    let vacuumed = vacuum(conn).is_ok();
    let emptied = matches!(db::wal_emptied(conn, "main"), Ok(true));
    if vacuumed && emptied {
        // Left set, the next try only does the same work again. Read under the write lock, so
        // nothing is written between the look and the clearing.
        let _ = Transaction::new_unchecked(conn, TransactionBehavior::Immediate).and_then(|tx| {
            if version()? == before {
                tx.execute("UPDATE link SET scrub = 0", [])?;
            }
            tx.commit()
        });
    }
}

/// Empties the log if nothing is in the way now, without the wait a busy database gets.
fn emptied_at_once(conn: &Connection) -> bool {
    let waited = conn.query_row("PRAGMA busy_timeout", [], |r| r.get::<_, i64>(0));
    let Ok(waited) = waited else {
        return false;
    };
    if conn.busy_timeout(Duration::ZERO).is_err() {
        return false;
    }
    let emptied = matches!(db::wal_emptied(conn, "main"), Ok(true));
    let restored = conn
        .busy_timeout(Duration::from_millis(waited.unsigned_abs()))
        .is_ok();
    emptied && restored
}

pub(crate) fn vacuum(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("VACUUM")
}

fn kind(e: &Event) -> &'static str {
    match e {
        Event::State { .. } => "state",
        Event::Paired { .. } => "paired",
        Event::Chat { .. } => "chat",
        Event::Message { .. } => "message",
        Event::Edit { .. } => "edit",
        Event::Revoke { .. } => "delete",
        Event::LidPn { .. } => "id pair",
        Event::NumberChanged { .. } => "number change",
        _ => "other",
    }
}

/// Stores one event.
fn event(tx: &Connection, e: &Event, now: i64) -> rusqlite::Result<()> {
    match e {
        Event::State { state } => connection(tx, state, now)?,
        Event::Paired { jid } => {
            tx.execute("UPDATE link SET self_jid = ?1", [normalise(jid)])?;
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
                return Ok(());
            };
            if let Some(name) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                tx.execute("UPDATE chats SET name = ?2 WHERE id = ?1", [&id, name])?;
            }
            if let Some(list) = members {
                // Those gone from the list, and no others: a name learned stays.
                let listed: Vec<String> = list.iter().filter_map(|m| normalise(&m.jid)).collect();
                for jid in member_ids(tx, &id)? {
                    if !listed.contains(&jid) {
                        tx.execute(
                            "DELETE FROM members WHERE chat_id = ?1 AND jid = ?2",
                            [&id, &jid],
                        )?;
                    }
                }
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
                return Ok(());
            };
            if !from_me {
                member(tx, &chat, &sender.jid, push_name.as_deref())?;
            }
            message(tx, &chat, id, &sender.jid, *from_me, *at_ms, body)?;
        }
        Event::Edit {
            chat,
            id,
            sender,
            text,
            at_ms,
        } => {
            let Some(chat) = sight(tx, chat, now)? else {
                return Ok(());
            };
            edit(tx, &chat, id, sender, text, *at_ms)?;
        }
        Event::Revoke {
            chat,
            id,
            sender,
            author,
            at_ms,
        } => {
            // A group's admin deletes a member's message in the member's name.
            // The id that names the chat, spelled as `chat_for` reads it.
            let group = std::iter::once(&chat.jid)
                .chain(&chat.alt)
                .find_map(|j| normalise(j))
                .is_some_and(|j| jid::is_group(&j));
            let by = match author {
                Some(author) if group => author,
                _ => sender,
            };
            let Some(chat) = sight(tx, chat, now)? else {
                return Ok(());
            };
            revoke(tx, &chat, id, by, *at_ms)?;
        }
        Event::LidPn { lid, phone } => pair(tx, lid, phone, now)?,
        Event::NumberChanged { old, new, new_lid } => {
            number_changed(tx, old, new, new_lid.as_deref(), now)?;
        }
        // Not kept: search reads words. Media is not fetched, and a lost line has nothing in it.
        Event::Reaction { .. }
        | Event::Receipt { .. }
        | Event::MediaReady { .. }
        | Event::MediaFailed { .. }
        | Event::Lost { .. } => {}
    }
    Ok(())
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
        // A link code is for a new session, so no account is linked.
        ConnState::Qr { .. } => {
            tx.execute("UPDATE link SET self_jid = NULL", [])?;
        }
        ConnState::Connected => {
            tx.execute("UPDATE link SET banned_until = NULL", [])?;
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
    // One chat has a group's id, or a person's phone and LID: an id of another kind, or a
    // second of one kind, is not another name for it.
    if let Some(first) = jids.first().cloned() {
        let mut kinds = Vec::new();
        jids.retain(|j| {
            let kind = jid::kind(j);
            let fits = jid::is_group(j) == jid::is_group(&first) && !kinds.contains(&kind);
            kinds.push(kind);
            fits
        });
    }
    for i in 0..jids.len() {
        if let Some(other) = counterpart(tx, &jids[i])?.filter(|o| !jids.contains(o)) {
            jids.push(other);
        }
    }
    let Some(first) = jids.first() else {
        return Ok(None);
    };
    let is_group = jid::is_group(first);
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

/// The chat an event names, made if this is its first sight. None when its id is there and is no
/// chat's (a status post's, a newsletter's, a bot's), whatever person its other id names.
fn sight(tx: &Connection, chat: &ChatRef, now: i64) -> rusqlite::Result<Option<String>> {
    if !chat.jid.is_empty() && normalise(&chat.jid).is_none() {
        return Ok(None);
    }
    // The pair first, so that one the event replaces does not name the chat.
    if let Some(alt) = &chat.alt {
        pair(tx, &chat.jid, alt, now)?;
    }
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
    for (old_lid, old_phone) in pairs(tx, &lid, &phone)? {
        if (&old_lid, &old_phone) != (&lid, &phone) {
            retire(tx, &old_lid, &old_phone)?;
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO lid_phones (lid, phone) VALUES (?1, ?2)",
        [&lid, &phone],
    )?;
    if find(tx, &lid)?.is_some() || find(tx, &phone)?.is_some() {
        chat_for(tx, &[&phone, &lid], now)?;
    }
    // What the phone alone asked for is the person's, and waits under one name.
    rehold(tx, &phone, &lid)?;
    // A change that waited to know who sent it.
    let waiting = {
        let mut st = tx.prepare(
            "SELECT DISTINCT h.chat_id, h.wa_id FROM held AS h
             JOIN messages AS m ON m.chat_id = h.chat_id AND m.wa_id = h.wa_id
             WHERE h.sender_jid IN (?1, ?2) OR m.sender_jid IN (?1, ?2)",
        )?;
        let rows = st.query_map([&lid, &phone], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (chat, id) in waiting {
        settle(tx, &chat, &id)?;
    }
    Ok(())
}

/// The known pairs that name `lid` or `phone`.
fn pairs(tx: &Connection, lid: &str, phone: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut st = tx.prepare("SELECT lid, phone FROM lid_phones WHERE lid = ?1 OR phone = ?2")?;
    let rows = st.query_map([lid, phone], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// A pair that no longer holds. The LID is the person: their chat lets the phone go and what
/// they said under it is kept as theirs, so whoever holds the number next is someone else.
fn retire(tx: &Connection, lid: &str, phone: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM lid_phones WHERE lid = ?1", [lid])?;
    tx.execute(
        "UPDATE chats SET pn_jid = NULL WHERE lid_jid = ?1 AND pn_jid = ?2",
        [lid, phone],
    )?;
    reassign(tx, phone, lid)
}

/// What was said or held under `from` is `to`'s. Nothing is replaced unseen: a row thrown out
/// is deleted, so its words are marked for the log.
fn reassign(tx: &Connection, from: &str, to: &str) -> rusqlite::Result<()> {
    if from == to {
        return Ok(());
    }
    tx.execute(
        "UPDATE messages SET sender_jid = ?2 WHERE sender_jid = ?1",
        [from, to],
    )?;
    rehold(tx, from, to)?;
    tx.execute(
        "INSERT INTO members (chat_id, jid, name)
         SELECT chat_id, ?2, name FROM members WHERE jid = ?1
         ON CONFLICT (chat_id, jid) DO UPDATE SET name = coalesce(members.name, excluded.name)",
        [from, to],
    )?;
    tx.execute("DELETE FROM members WHERE jid = ?1", [from])?;
    Ok(())
}

/// What is held under `from` is `to`'s, the newest of each change.
fn rehold(tx: &Connection, from: &str, to: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO held (chat_id, wa_id, sender_jid, deleted, text, at)
         SELECT chat_id, wa_id, ?2, deleted, text, at FROM held WHERE sender_jid = ?1
         ON CONFLICT (chat_id, wa_id, sender_jid, deleted)
         DO UPDATE SET text = excluded.text, at = excluded.at WHERE excluded.at > held.at",
        [from, to],
    )?;
    tx.execute("DELETE FROM held WHERE sender_jid = ?1", [from])?;
    Ok(())
}

/// The person with the phone `old` has `new` now. Their chat takes it, merged with any chat of
/// that number that is not another person's.
fn number_changed(
    tx: &Connection,
    old: &str,
    new: &str,
    new_lid: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    let (Some(old), Some(new)) = (normalise(old), normalise(new)) else {
        return Ok(());
    };
    if !old.ends_with(jid::PHONE) || !new.ends_with(jid::PHONE) {
        return Ok(());
    }
    let new_lid = new_lid
        .and_then(normalise)
        .filter(|l| l.ends_with(jid::LID));
    let old_lid = counterpart(tx, &old)?;
    let lid = new_lid.or_else(|| old_lid.clone());
    let mut chat = find(tx, &old)?;
    if chat.is_none()
        && let Some(old_lid) = &old_lid
    {
        chat = find(tx, old_lid)?;
    }
    // Another person's pair with the new number is over,
    // before anything moves onto that number: what was said under it is theirs.
    for (other, phone) in pairs(tx, "", &new)? {
        if Some(&other) != lid.as_ref() {
            retire(tx, &other, &phone)?;
        }
    }
    match &old_lid {
        Some(old_lid) => retire(tx, old_lid, &old)?,
        None => reassign(tx, &old, lid.as_ref().unwrap_or(&new))?,
    }
    if let (Some(from), Some(to)) = (&old_lid, &lid)
        && from != to
    {
        reassign(tx, from, to)?;
        tx.execute("UPDATE chats SET lid_jid = NULL WHERE lid_jid = ?1", [from])?;
    }
    if let Some(mut id) = chat {
        tx.execute("UPDATE chats SET pn_jid = NULL WHERE id = ?1", [&id])?;
        if let Some(other) = find(tx, &new)?.filter(|other| *other != id) {
            id = merge(tx, &id, &other)?;
        }
        tx.execute("UPDATE chats SET pn_jid = ?2 WHERE id = ?1", [&id, &new])?;
    }
    if let Some(lid) = &lid {
        pair(tx, lid, &new, now)?;
    }
    Ok(())
}

fn member_ids(tx: &Connection, chat: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = tx.prepare("SELECT jid FROM members WHERE chat_id = ?1")?;
    let ids = st.query_map([chat], |r| r.get(0))?;
    ids.collect()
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
    sender: String,
    deleted: bool,
    edited_at: Option<i64>,
}

fn row(tx: &Connection, chat: &str, id: &str) -> rusqlite::Result<Option<Row>> {
    tx.query_row(
        "SELECT sender_jid, deleted, edited_at FROM messages WHERE chat_id = ?1 AND wa_id = ?2",
        [chat, id],
        |r| {
            Ok(Row {
                sender: r.get(0)?,
                deleted: r.get(1)?,
                edited_at: r.get(2)?,
            })
        },
    )
    .optional()
}

/// Stores a new message and obeys what came before it. A replay changes nothing.
fn message(
    tx: &Connection,
    chat: &str,
    id: &str,
    sender: &str,
    from_me: bool,
    at: i64,
    body: &Body,
) -> rusqlite::Result<()> {
    let (mut file_name, mut seconds) = (None, None);
    let (kind, text) = match body {
        Body::Text { text } => ("text", Some(text.as_str())),
        Body::Voice { seconds: long, .. } => {
            seconds = Some(*long);
            ("voice", None)
        }
        Body::Media {
            kind,
            caption,
            name,
            ..
        } => {
            file_name = name.as_deref();
            (
                match kind {
                    MediaKind::Image => "image",
                    MediaKind::Video => "video",
                    MediaKind::Document => "document",
                    MediaKind::Sticker => "sticker",
                },
                caption.as_deref(),
            )
        }
    };
    if row(tx, chat, id)?.is_some() {
        return Ok(());
    }
    let sender = person(tx, sender)?;
    tx.execute(
        "INSERT INTO messages
           (chat_id, wa_id, sender_jid, from_me, at, kind, text, file_name, seconds, account)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, (SELECT self_jid FROM link))",
        params![
            chat, id, sender, from_me, at, kind, text, file_name, seconds
        ],
    )?;
    settle(tx, chat, id)
}

/// Obeys the edits and deletes held for a message that is here, each only if it was the
/// sender's. One from an id that may yet prove to be theirs stays held.
pub(crate) fn settle(tx: &Connection, chat: &str, id: &str) -> rusqlite::Result<()> {
    let Some(Row {
        sender,
        deleted,
        edited_at,
    }) = row(tx, chat, id)?
    else {
        return Ok(());
    };
    if deleted {
        // A merge can bring the delete to a change held on the other side.
        tx.execute(
            "DELETE FROM held WHERE chat_id = ?1 AND wa_id = ?2",
            [chat, id],
        )?;
        return Ok(());
    }
    if let Some(at) = edited_at {
        // A merge can bring a newer edit to an older one held on the other side.
        tx.execute(
            "DELETE FROM held
             WHERE chat_id = ?1 AND wa_id = ?2 AND NOT deleted AND at <= ?3",
            params![chat, id, at],
        )?;
    }
    let held = {
        let mut st = tx.prepare(
            "SELECT sender_jid, deleted, text, at FROM held
             WHERE chat_id = ?1 AND wa_id = ?2 ORDER BY deleted, at",
        )?;
        let rows = st.query_map([chat, id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (by, deleted, text, at) in held {
        let whose = who(tx, &sender, &by)?;
        if whose == Who::Unknown {
            continue;
        }
        tx.execute(
            "DELETE FROM held
             WHERE chat_id = ?1 AND wa_id = ?2 AND sender_jid = ?3 AND deleted = ?4",
            params![chat, id, by, deleted],
        )?;
        if whose == Who::Same {
            if deleted {
                revoke(tx, chat, id, &by, at)?;
            } else if let Some(text) = text {
                edit(tx, chat, id, &by, &text, at)?;
            }
        }
    }
    Ok(())
}

/// Keeps a change until its sender is known; the newest of one sender's edits.
fn hold(
    tx: &Connection,
    chat: &str,
    id: &str,
    by: &str,
    text: Option<&str>,
    at: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO held (chat_id, wa_id, sender_jid, deleted, text, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (chat_id, wa_id, sender_jid, deleted)
         DO UPDATE SET text = excluded.text, at = excluded.at WHERE excluded.at > held.at",
        params![chat, id, person(tx, by)?, text.is_none(), text, at],
    )?;
    Ok(())
}

/// An edit. Only the sender's is obeyed.
fn edit(
    tx: &Connection,
    chat: &str,
    id: &str,
    by: &str,
    text: &str,
    at: i64,
) -> rusqlite::Result<()> {
    let Some(r) = row(tx, chat, id)? else {
        return hold(tx, chat, id, by, Some(text), at);
    };
    if r.deleted || r.edited_at.is_some_and(|was| was >= at) {
        return Ok(());
    }
    match who(tx, &r.sender, by)? {
        Who::Other => {}
        Who::Unknown => hold(tx, chat, id, by, Some(text), at)?,
        Who::Same => {
            tx.execute(
                "UPDATE messages SET text = ?3, edited_at = ?4
                 WHERE chat_id = ?1 AND wa_id = ?2",
                params![chat, id, text, at],
            )?;
            // An older edit held under another id has had its turn.
            tx.execute(
                "DELETE FROM held
                 WHERE chat_id = ?1 AND wa_id = ?2 AND NOT deleted AND at <= ?3",
                params![chat, id, at],
            )?;
        }
    }
    Ok(())
}

/// A delete for everyone. The words go.
fn revoke(tx: &Connection, chat: &str, id: &str, by: &str, at: i64) -> rusqlite::Result<()> {
    let Some(r) = row(tx, chat, id)? else {
        return hold(tx, chat, id, by, None, at);
    };
    if r.deleted {
        return Ok(());
    }
    match who(tx, &r.sender, by)? {
        Who::Other => {}
        Who::Unknown => hold(tx, chat, id, by, None, at)?,
        Who::Same => {
            tx.execute(
                "UPDATE messages SET deleted = 1, text = NULL, file_name = NULL, seconds = NULL
                 WHERE chat_id = ?1 AND wa_id = ?2",
                [chat, id],
            )?;
            // A deleted message takes no edit, whoever it is held for.
            tx.execute(
                "DELETE FROM held WHERE chat_id = ?1 AND wa_id = ?2",
                [chat, id],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_emptied_even_when_vacuum_fails() {
        let dir = tempfile::tempdir().unwrap();
        let _store = crate::Store::open(dir.path()).unwrap();
        let path = dir.path().join(crate::FILE);
        let conn = db::open(&path, crate::store::MIGRATIONS, db::Durability::Full).unwrap();
        conn.execute("UPDATE link SET scrub = 1", []).unwrap();
        let log = dir.path().join(format!("{}-wal", crate::FILE));
        assert!(std::fs::metadata(&log).unwrap().len() > 0);
        scrub(&conn, |_| Err(rusqlite::Error::InvalidQuery));
        assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
        let due: bool = conn
            .query_row("SELECT scrub FROM link", [], |r| r.get(0))
            .unwrap();
        assert!(due, "the mark stays for the next try");
    }

    fn marked(dir: &std::path::Path) -> Connection {
        let _store = crate::Store::open(dir).unwrap();
        let conn = again(dir);
        conn.execute("UPDATE link SET scrub = 1", []).unwrap();
        conn
    }

    fn again(dir: &std::path::Path) -> Connection {
        let path = dir.join(crate::FILE);
        db::open(&path, crate::store::MIGRATIONS, db::Durability::Full).unwrap()
    }

    fn due(conn: &Connection) -> bool {
        conn.query_row("SELECT scrub FROM link", [], |r| r.get(0))
            .unwrap()
    }

    /// A rewrite behind an open read would only grow the log by the whole database, each time.
    #[test]
    fn nothing_is_rewritten_while_a_reader_is_in_the_way() {
        let dir = tempfile::tempdir().unwrap();
        let conn = marked(dir.path());
        let reader = again(dir.path());
        reader.execute_batch("BEGIN").unwrap();
        assert!(due(&reader), "the read is open");
        let mut rewrites = 0;
        scrub(&conn, |_| {
            rewrites += 1;
            Ok(())
        });
        assert_eq!(rewrites, 0);
        assert!(due(&conn), "the mark stays for the next try");
        reader.execute_batch("COMMIT").unwrap();
        scrub(&conn, |c| {
            rewrites += 1;
            vacuum(c)
        });
        assert_eq!(rewrites, 1);
        assert!(!due(&conn));
    }

    #[test]
    fn a_mark_set_by_another_connection_meanwhile_stays() {
        let dir = tempfile::tempdir().unwrap();
        let conn = marked(dir.path());
        let other = again(dir.path());
        scrub(&conn, |c| {
            vacuum(c)?;
            other.execute("UPDATE link SET scrub = 1, cursor = cursor + 1", [])?;
            Ok(())
        });
        assert!(due(&conn), "what the other removed is not scrubbed yet");
        scrub(&conn, vacuum);
        assert!(!due(&conn));
    }
}
