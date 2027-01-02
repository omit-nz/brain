//! Nodes closed by the answer they wait for, once it is posted. The rooms are the caller's to
//! read.

use brain_index::records::{WriteError, Writer};

use crate::store::Work;
use crate::verbs::{self, Outcome, answer_line};

pub trait RoomPosts {
    /// The posts of `room` dated at or after the second `since_s`, copies too. A room that
    /// cannot be read is an error, never no posts.
    fn posts_since(&self, room: &str, since_s: i64) -> anyhow::Result<Vec<RoomPost>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPost {
    pub uuid: String,
    pub author: String,
    pub text: String,
    pub at_s: i64,
    /// The id of the post this one is a copy of.
    pub copy_of: Option<String>,
    /// Whether it says it was written at a terminal. One that does not is an agent's.
    pub at_terminal: bool,
}

#[derive(Debug)]
pub struct Sweep {
    /// Each node whose answer is there, and how its close went.
    pub closes: Vec<(String, Result<Outcome, WriteError>)>,
    /// Each room that could not be read, and why.
    pub unread: Vec<(String, anyhow::Error)>,
}

struct Waiting {
    node: String,
    version: i64,
    room: String,
    author: String,
    since_s: i64,
}

/// Closes each node whose answer is posted, with the earliest typed at a terminal, or with none,
/// the earliest. An agent's post closes it as an agent does. What waits is read before any room is,
/// so a node changed while a room is read is stale and stays as it is.
pub fn sweep(work: &mut Work, rooms: &dyn RoomPosts, now_ms: i64) -> anyhow::Result<Sweep> {
    let waiting = work
        .conn
        .prepare(
            "SELECT c.node, n.version, c.room, c.author, c.since
               FROM work_clears c JOIN work_nodes n ON n.id = c.node
              ORDER BY c.room, c.node",
        )?
        .query_map([], |r| {
            Ok(Waiting {
                node: r.get(0)?,
                version: r.get(1)?,
                room: r.get(2)?,
                author: r.get(3)?,
                since_s: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut swept = Sweep {
        closes: Vec::new(),
        unread: Vec::new(),
    };
    for in_room in waiting.chunk_by(|a, b| a.room == b.room) {
        let room = &in_room[0].room;
        let from = in_room.iter().map(|w| w.since_s).min().unwrap_or_default();
        let posts = match rooms.posts_since(room, from) {
            Ok(posts) => posts,
            Err(why) => {
                swept.unread.push((room.clone(), why));
                continue;
            }
        };
        for w in in_room {
            let line = answer_line(&w.node);
            let answer = posts
                .iter()
                .filter(|p| p.at_s > w.since_s && p.author == w.author && holds(&p.text, &line))
                // Evidence names a post, so one with no id is none.
                .filter(|p| !p.copy_of.as_ref().unwrap_or(&p.uuid).trim().is_empty())
                .min_by_key(|p| (!p.at_terminal, p.at_s, &p.uuid));
            let Some(answer) = answer else {
                continue;
            };
            // Search leaves copies out, so a copy is named by its original.
            let evidence = format!("room:{}", answer.copy_of.as_ref().unwrap_or(&answer.uuid));
            let writer = if answer.at_terminal {
                Writer::Daemon
            } else {
                Writer::Agent(None)
            };
            let close = verbs::done(work, writer, now_ms, &w.node, w.version, &evidence);
            swept.closes.push((w.node.clone(), close));
        }
    }
    Ok(swept)
}

/// Whether a line of `text` begins with `line`, with white space or nothing after it.
fn holds(text: &str, line: &str) -> bool {
    text.lines()
        .filter_map(|l| l.strip_prefix(line))
        .any(|rest| rest.chars().next().is_none_or(char::is_whitespace))
}
