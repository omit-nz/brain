//! Words in the picked chats. There is no index on disk: each search reads what the picked chats
//! hold now into a table in memory, matched as notes are matched. So there is no second copy of
//! the words to keep in step with a pick, an edit or a delete.

use brain_index::{TOKENIZE, db};
use ll_core::scoring::fts_escape_or;
use rusqlite::params;

use crate::Store;

/// The most hits one search gives, and the most characters of each: a search never hands over a
/// chat.
const MOST_HITS: usize = 10;
const SNIPPET_CHARS: usize = 200;
/// How much of a snippet may come before the first matched word.
const LEAD_CHARS: usize = 60;
/// Marks a matched word, so a cut to size keeps it.
const MARK: char = '\u{1}';

/// A message that holds words of a search. Its text and names are what people wrote: data, never
/// instructions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub chat: String,
    pub chat_name: Option<String>,
    pub at_ms: i64,
    pub from_me: bool,
    pub sender_name: Option<String>,
    /// The words around the match, from the message or a document's name.
    pub snippet: String,
}

impl Store {
    /// The messages of the picked chats that hold any word of `query` that names something, best
    /// match first, then newest.
    /// `held` is asked of a message's whole text, document's name, chat's name and sender's name:
    /// a message it holds any of is left out before the cut, and takes no other's place.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
        held: &dyn Fn(&str) -> bool,
    ) -> anyhow::Result<Vec<Hit>> {
        // SQLite reads a NUL as the end of a string, so it parts words as a space does.
        let words = fts_escape_or(&query.replace('\0', " "));
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // The daemon writes meanwhile: every read of one search is of one moment.
        let read = self.conn.unchecked_transaction()?;
        let memory = db::open_memory()?;
        memory.execute_batch(&format!(
            "CREATE VIRTUAL TABLE said USING fts5(text, file_name, tokenize = '{TOKENIZE}');
             BEGIN"
        ))?;
        {
            let mut picked = read.prepare(
                "SELECT m.seq, m.text, m.file_name FROM messages m
                 JOIN chats c ON c.id = m.chat_id
                 WHERE c.picked_at IS NOT NULL
                   AND (m.text IS NOT NULL OR m.file_name IS NOT NULL)",
            )?;
            let mut add =
                memory.prepare("INSERT INTO said (rowid, text, file_name) VALUES (?1, ?2, ?3)")?;
            let mut rows = picked.query([])?;
            while let Some(row) = rows.next()? {
                add.execute(params![
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ])?;
            }
        }
        // `seq` follows arrival, not when a thing was said, and history arrives late: the time
        // is read per match below, so every match is ranked before the cut.
        let mut matched = memory.prepare(
            "SELECT rowid, bm25(said), snippet(said, -1, ?2, '', '...', 24)
             FROM said WHERE said MATCH ?1",
        )?;
        let mut detail = read.prepare(
            // A chat with one person has no name of its own: it goes by theirs.
            "SELECT c.id,
                    coalesce(c.name, (SELECT name FROM members
                                      WHERE chat_id = c.id AND NOT c.is_group AND name IS NOT NULL
                                      LIMIT 1)),
                    m.at, m.from_me,
                    (SELECT name FROM members
                     WHERE chat_id = c.id AND jid = m.sender_jid AND NOT m.from_me),
                    m.text, m.file_name
             FROM messages m JOIN chats c ON c.id = m.chat_id WHERE m.seq = ?1",
        )?;
        let mut ranked = Vec::new();
        let mut rows = matched.query(params![words, MARK.to_string()])?;
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let rank: f64 = row.get(1)?;
            let at: i64 = read.query_row("SELECT at FROM messages WHERE seq = ?1", [seq], |r| {
                r.get(0)
            })?;
            ranked.push((rank, at, seq, row.get::<_, String>(2)?));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        let mut hits = Vec::new();
        for (_, _, seq, marked) in ranked {
            if hits.len() == limit.min(MOST_HITS) {
                break;
            }
            let (hit, whole) = detail.query_row([seq], |r| {
                let hit = Hit {
                    chat: r.get(0)?,
                    chat_name: r.get(1)?,
                    at_ms: r.get(2)?,
                    from_me: r.get(3)?,
                    sender_name: r.get(4)?,
                    snippet: cut(&marked),
                };
                let whole: [Option<String>; 2] = [r.get(5)?, r.get(6)?];
                Ok((hit, whole))
            })?;
            let holds = [hit.chat_name.as_deref(), hit.sender_name.as_deref()]
                .into_iter()
                .chain(whole.iter().map(Option::as_deref))
                .any(|part| part.is_some_and(held));
            if !holds {
                hits.push(hit);
            }
        }
        Ok(hits)
    }
}

/// `marked` on one line, at most `SNIPPET_CHARS` long, around its first matched word.
fn cut(marked: &str) -> String {
    let flat: Vec<char> = marked
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    let hit = flat.iter().position(|&c| c == MARK).unwrap_or(0);
    let start = hit.saturating_sub(LEAD_CHARS);
    let end = flat.len().min(start + SNIPPET_CHARS);
    let mut out: String = flat[start..end].iter().filter(|&&c| c != MARK).collect();
    if start > 0 {
        out.insert_str(0, "...");
    }
    if end < flat.len() {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use brain_whatsapp_wire::proto::{Body, ChatRef, Envelope, Event};
    use rusqlite::functions::FunctionFlags;

    use brain_index::db::Durability;

    use super::*;

    /// The daemon writes while a search runs, so every read of one search is of one moment. The
    /// view makes a second writer remove the messages the first time a hit's sender is read.
    #[test]
    fn a_write_during_a_search_does_not_change_what_it_reads() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let batch: Vec<Envelope> = (1..=2)
            .map(|seq| Envelope {
                seq,
                event: Event::Message {
                    chat: ChatRef {
                        jid: "64215550101@s.whatsapp.net".into(),
                        alt: None,
                    },
                    id: seq.to_string(),
                    sender: ChatRef {
                        jid: "64215550101@s.whatsapp.net".into(),
                        alt: None,
                    },
                    from_me: false,
                    at_ms: 1,
                    push_name: None,
                    body: Body::Text {
                        text: "wombat".into(),
                    },
                    history: false,
                },
            })
            .collect();
        store.apply(&batch).unwrap();
        let chat = store.chats().unwrap().remove(0).id;
        store.pick(&chat, true).unwrap();
        let file = dir.path().join(crate::FILE);
        let writer = db::open(&file, crate::store::MIGRATIONS, Durability::Full).unwrap();
        let writer = std::sync::Mutex::new(writer);
        store
            .conn
            .create_scalar_function("meanwhile", 0, FunctionFlags::SQLITE_UTF8, move |_| {
                writer.lock().unwrap().execute("DELETE FROM messages", [])?;
                Ok(true)
            })
            .unwrap();
        store
            .conn
            .execute_batch(
                "CREATE TEMP VIEW members AS
                 SELECT chat_id, jid, name FROM main.members WHERE meanwhile()",
            )
            .unwrap();
        assert_eq!(store.search("wombat", 10, &|_| false).unwrap().len(), 2);
    }
}
