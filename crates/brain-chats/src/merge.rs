//! Two chat rows found to be one chat become the older one. A message both held becomes one,
//! deleted if either was, with the newest words. The chat stays picked if either was.

use crate::ingest::settle;
use rusqlite::{Connection, params};

/// Merges chats `a` and `b`; returns the one kept.
pub(crate) fn merge(tx: &Connection, a: &str, b: &str) -> rusqlite::Result<String> {
    let (kept, gone): (String, String) = tx.query_row(
        "SELECT
           (SELECT id FROM chats WHERE id IN (?1, ?2) ORDER BY created_at, id LIMIT 1),
           (SELECT id FROM chats WHERE id IN (?1, ?2) ORDER BY created_at DESC, id DESC LIMIT 1)",
        [a, b],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let both = [&kept, &gone];
    // A message both held: deleted if either was, with the newest words.
    tx.execute(
        "UPDATE messages AS k SET
           deleted = max(k.deleted, g.deleted),
           text = CASE WHEN k.deleted OR g.deleted THEN NULL
                    WHEN g.edited_at > coalesce(k.edited_at, 0) THEN g.text ELSE k.text END,
           edited_at = nullif(max(coalesce(k.edited_at, 0), coalesce(g.edited_at, 0)), 0),
           from_me = max(k.from_me, g.from_me),
           file_name = CASE WHEN k.deleted OR g.deleted THEN NULL
                         ELSE coalesce(k.file_name, g.file_name) END,
           seconds = CASE WHEN k.deleted OR g.deleted THEN NULL
                       ELSE coalesce(k.seconds, g.seconds) END
         FROM messages AS g
         WHERE k.chat_id = ?1 AND g.chat_id = ?2 AND g.wa_id = k.wa_id",
        both,
    )?;
    tx.execute(
        "DELETE FROM messages WHERE chat_id = ?2
           AND wa_id IN (SELECT wa_id FROM messages WHERE chat_id = ?1)",
        both,
    )?;
    tx.execute("UPDATE messages SET chat_id = ?1 WHERE chat_id = ?2", both)?;
    tx.execute(
        "INSERT INTO held (chat_id, wa_id, sender_jid, deleted, text, at)
         SELECT ?1, wa_id, sender_jid, deleted, text, at FROM held WHERE chat_id = ?2
         ON CONFLICT (chat_id, wa_id, sender_jid, deleted)
         DO UPDATE SET text = excluded.text, at = excluded.at WHERE excluded.at > held.at",
        both,
    )?;
    tx.execute("DELETE FROM held WHERE chat_id = ?1", [&gone])?;
    // A change held on one side for a message of the other is checked like any that came first.
    let arrived = {
        let mut st = tx.prepare(
            "SELECT DISTINCT h.wa_id FROM held AS h
             JOIN messages AS m ON m.chat_id = h.chat_id AND m.wa_id = h.wa_id
             WHERE h.chat_id = ?1",
        )?;
        let ids = st.query_map([&kept], |r| r.get::<_, String>(0))?;
        ids.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in arrived {
        settle(tx, &kept, &id)?;
    }
    tx.execute(
        "INSERT INTO members (chat_id, jid, name)
           SELECT ?1, jid, name FROM members WHERE chat_id = ?2
         ON CONFLICT (chat_id, jid) DO UPDATE SET name = coalesce(members.name, excluded.name)",
        both,
    )?;
    tx.execute("DELETE FROM members WHERE chat_id = ?1", [&gone])?;
    let (pn, lid, name, picked): (Option<String>, Option<String>, Option<String>, Option<i64>) = tx
        .query_row(
            "DELETE FROM chats WHERE id = ?1 RETURNING pn_jid, lid_jid, name, picked_at",
            [&gone],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    tx.execute(
        "UPDATE chats SET pn_jid = coalesce(pn_jid, ?2), lid_jid = coalesce(lid_jid, ?3),
           name = coalesce(name, ?4), picked_at = coalesce(picked_at, ?5)
         WHERE id = ?1",
        params![kept, pn, lid, name, picked],
    )?;
    Ok(kept)
}
