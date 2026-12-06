//! What one pass of hours reads besides the screen: the person's decisions quoted in rooms, and
//! where they last typed into a session. `brain-hours` reads neither; it is handed them here.

use brain_hours::{Lines, SIGNAL_WINDOW_MS, Signals, client_line, lines};
use brain_index::sessions::Sessions;
use brain_note::Vault;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::room;

/// A quote is posted after the minute it cites, so posts are read this long past a pass's end.
const POSTED_AFTER: SignedDuration = SignedDuration::from_hours(2);

/// The lines quoting `me` by first name at a minute from `from` to `to`, with every room's client
/// lines, and how many posts or rooms could not be read.
pub fn read(
    vault: &Vault,
    me: &str,
    from: Timestamp,
    to: Timestamp,
    tz: &TimeZone,
) -> anyhow::Result<(Lines, usize)> {
    let name = me.split_whitespace().next().unwrap_or_default();
    let window = SignedDuration::from_millis(SIGNAL_WINDOW_MS);
    let posted = room::posted_between(vault, from - window, to + POSTED_AFTER)?;
    let posts: Vec<_> = posted.posts.iter();
    let posts: Vec<_> = posts
        .map(|(at, post)| (*at, post.room.as_str(), post.body.as_str()))
        .collect();
    let every = room::posted_between(vault, Timestamp::MIN, Timestamp::MAX)?;
    let clients = every.posts.iter().filter_map(|(at, post)| {
        let value = client_line(&post.body)?;
        Some((post.room.clone(), at.as_millisecond(), value.to_string()))
    });
    let unreadable = posted.unreadable.max(every.unreadable);
    Ok((Lines::new(lines(&posts, name, tz), clients.collect()), unreadable))
}

/// What `brain_hours::record` asks of each piece's end: the lines at that minute, and where the
/// person last typed. `sessions` is `None` while reading sessions is off or paused.
pub fn signals<'a>(
    lines: &'a Lines,
    sessions: Option<&'a Sessions>,
) -> impl Fn(i64) -> anyhow::Result<Signals> + 'a {
    move |at_ms| {
        let (lines, room_clients) = lines.at(at_ms);
        let typed = match sessions {
            Some(sessions) => sessions.typed_before(at_ms, SIGNAL_WINDOW_MS)?,
            None => None,
        };
        Ok(Signals {
            lines,
            room_clients,
            typed,
        })
    }
}
