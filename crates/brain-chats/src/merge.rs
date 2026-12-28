//! Two chat rows found to be one chat become the older one. A message both held becomes one,
//! deleted if either was, with the newest words. The chat stays picked if either was.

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
    // A row that only holds an early edit or delete gives its change to the arrived message.
    tx.execute(
        "UPDATE messages AS k SET
           deleted = max(k.deleted, g.deleted),
           text = CASE WHEN g.edited_at > coalesce(k.edited_at, 0) OR (g.arrived AND NOT k.arrived
                    AND k.edited_at IS NULL) THEN g.text ELSE k.text END,
           edited_at = nullif(max(coalesce(k.edited_at, 0), coalesce(g.edited_at, 0)), 0),
           sender_jid = CASE WHEN g.arrived AND NOT k.arrived THEN g.sender_jid ELSE k.sender_jid END,
           from_me = max(k.from_me, g.from_me),
           at = CASE WHEN g.arrived AND NOT k.arrived THEN g.at ELSE k.at END,
           kind = CASE WHEN g.arrived AND NOT k.arrived THEN g.kind ELSE k.kind END,
           arrived = max(k.arrived, g.arrived)
         FROM messages AS g
         WHERE k.chat_id = ?1 AND g.chat_id = ?2 AND g.wa_id = k.wa_id",
        both,
    )?;
    tx.execute(
        "UPDATE messages SET text = NULL WHERE chat_id = ?1 AND deleted",
        [&kept],
    )?;
    tx.execute(
        "DELETE FROM messages WHERE chat_id = ?2
           AND wa_id IN (SELECT wa_id FROM messages WHERE chat_id = ?1)",
        both,
    )?;
    tx.execute("UPDATE messages SET chat_id = ?1 WHERE chat_id = ?2", both)?;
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
