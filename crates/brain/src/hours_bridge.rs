//! The bridge: hours from the segments a capture already running on this computer keeps in its
//! own file, until brain's own capture takes over. That file is opened to read only, and of it
//! only the segment rows and the kind of each app: a title or an address is held for the pass
//! and written nowhere.

use std::path::Path;

use brain_hours::{AppType, Hours, Segment, record};
use brain_index::db;
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::{Connection, ErrorCode};

use crate::config::Config;
use crate::{hours_lines, sessions};

/// When the last pass that counted ran, in milliseconds. Until one has, a pass reads from the
/// oldest segment.
const SINCE: &str = "bridge_since";

/// The directory's count of its changes, which the store keeps, and the count the last pass
/// placed by: while they differ, a pass reads from the oldest segment again.
const DIRECTORY: &str = "directory_version";
const PLACED_BY: &str = "bridge_directory";

/// Why the last pass counted nothing, until one counts again.
const GAP: &str = "bridge_gap";

/// A pass reads again what ended this long before the last one: a session is read once it is
/// quiet, and a decision is quoted after its minute.
const AGAIN_MS: i64 = 24 * 3_600_000;

/// The capture closes a segment after two idle minutes, so one longer than a day is a bad row,
/// not time at the screen: it is left unread, where cutting it would write a piece for every
/// five minutes of it.
const LONGEST_S: i64 = 24 * 3_600;

/// Why a pass counted nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    Missing,
    Locked,
    Unreadable,
}

impl Gap {
    const ALL: [(Gap, &str); 3] = [
        (Gap::Missing, "missing"),
        (Gap::Locked, "locked"),
        (Gap::Unreadable, "unreadable"),
    ];

    pub fn why(self) -> &'static str {
        match self {
            Gap::Missing => "the capture's file is not there",
            Gap::Locked => "the capture's file is in use",
            Gap::Unreadable => "the capture's file cannot be read",
        }
    }
}

/// The gap hours are in: why the last pass counted nothing, and when a pass last counted.
pub fn kept_gap(hours: &Hours) -> anyhow::Result<Option<(Option<Timestamp>, Gap)>> {
    let Some(word) = hours.setting(GAP)? else {
        return Ok(None);
    };
    let since = hours
        .setting(SINCE)?
        .and_then(|ms| Timestamp::from_millisecond(ms.parse().ok()?).ok());
    Ok(Gap::ALL
        .into_iter()
        .find(|(_, w)| *w == word)
        .map(|(gap, _)| (since, gap)))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Counted {
    /// Closed segments read, the private ones among them.
    pub segments: usize,
    pub pieces: u32,
    pub placed: u32,
    pub unreadable_posts: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Passed {
    /// The config names no capture's file.
    Unnamed,
    /// Hours are off, so the file was not opened.
    Off,
    Gap(Gap),
    Counted(Counted),
}

impl Passed {
    pub fn said(&self) -> String {
        match self {
            Passed::Unnamed => "hours: no capture's file is named to count from".into(),
            Passed::Off => "hours: off; nothing is counted".into(),
            Passed::Gap(gap) => format!("hours: nothing counted: {}", gap.why()),
            Passed::Counted(c) => {
                let Counted {
                    segments,
                    pieces,
                    placed,
                    ..
                } = c;
                let mut said =
                    format!("hours: segments {segments}, pieces {pieces}, placed {placed}");
                if let Some(unread) = self.unread() {
                    said.push_str(&format!("; {unread}"));
                }
                said
            }
        }
    }

    fn unread(&self) -> Option<String> {
        match self {
            Passed::Counted(c) if c.unreadable_posts > 0 => Some(format!(
                "rooms or posts that could not be read {}",
                c.unreadable_posts
            )),
            _ => None,
        }
    }

    /// What of a pass needs someone: a gap, or posts it could not read.
    pub fn trouble(&self) -> Option<String> {
        match self {
            Passed::Gap(_) => Some(self.said()),
            _ => self.unread().map(|unread| format!("hours: {unread}")),
        }
    }
}

/// One pass: the capture's closed segments since the day before the last pass, each cut into
/// pieces and placed by the rules, with the person's decisions in rooms and where they typed.
/// All of a pass is kept or none of it.
pub fn pass(dirs: &Dirs, vault: &Vault, now: Timestamp) -> anyhow::Result<Passed> {
    let config = Config::load(dirs)?;
    let Some(old) = &config.hours.old_capture else {
        return Ok(Passed::Unnamed);
    };
    let hours = Hours::open(&dirs.data)?;
    if !hours.is_on()? {
        return Ok(Passed::Off);
    }
    // Read before the directory is: a change that lands during the pass leaves the counts apart.
    let version = hours.setting(DIRECTORY)?;
    let placed_by = hours.setting(PLACED_BY)?;
    let since = hours
        .setting(SINCE)?
        .filter(|_| version == placed_by)
        .and_then(|ms| ms.parse().ok());
    let segments = match read(old, since, &config.hours.terminals) {
        Ok(segments) => segments,
        Err(gap) => {
            let word = Gap::ALL
                .into_iter()
                .find(|(g, _)| *g == gap)
                .map(|(_, w)| w);
            hours.set_setting(GAP, word)?;
            return Ok(Passed::Gap(gap));
        }
    };
    let (lines, unreadable_posts) = hours_lines::read(vault, &config.me, &TimeZone::system())?;
    let sessions = sessions::typing(dirs, now)?;
    let signals = hours_lines::signals(&lines, sessions.as_ref());
    let directory = hours.directory()?;
    let now_ms = now.as_millisecond();
    hours.transaction(|| {
        let mut counted = Counted {
            segments: segments.len(),
            unreadable_posts,
            ..Counted::default()
        };
        for segment in &segments {
            let wrote = record(segment, "seg:old", &directory, &hours, now_ms, &signals)?;
            counted.pieces += wrote.pieces;
            counted.placed += wrote.placed;
        }
        hours.set_setting(SINCE, Some(&now_ms.to_string()))?;
        hours.set_setting(GAP, None)?;
        hours.set_setting(PLACED_BY, version.as_deref())?;
        Ok(Passed::Counted(counted))
    })
}

fn read(old: &Path, since_ms: Option<i64>, terminals: &[String]) -> Result<Vec<Segment>, Gap> {
    let conn = match db::open_read_only(old) {
        Ok(Some(conn)) => conn,
        Ok(None) => return Err(Gap::Missing),
        Err(e) => return Err(gap(e.downcast_ref())),
    };
    segments(&conn, since_ms, terminals).map_err(|e| gap(Some(&e)))
}

fn gap(e: Option<&rusqlite::Error>) -> Gap {
    match e.and_then(rusqlite::Error::sqlite_error_code) {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Gap::Locked,
        _ => Gap::Unreadable,
    }
}

/// The closed segments that ended since the day before `since_ms`. The capture
/// keeps seconds; hours keep milliseconds.
fn segments(
    conn: &Connection,
    since_ms: Option<i64>,
    terminals: &[String],
) -> rusqlite::Result<Vec<Segment>> {
    let from = since_ms.map_or(i64::MIN, |ms| (ms - AGAIN_MS).div_euclid(1000));
    let mut stmt = conn.prepare(
        "SELECT s.uid, s.bundle_id, s.title, s.url, s.started_at, s.ended_at, s.private, a.type
         FROM screen_segments s LEFT JOIN screen_apps a ON a.bundle_id = s.bundle_id
         WHERE s.ended_at >= ?1 AND s.ended_at - s.started_at <= ?2",
    )?;
    let rows = stmt.query_map([from, LONGEST_S], |r| {
        let text = |column| {
            Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(column)?.unwrap_or_default())
        };
        let bundle_id = text(1)?;
        let app_type = if terminals.contains(&bundle_id) {
            AppType::Terminal
        } else {
            AppType::parse(&text(7)?)
        };
        Ok(Segment {
            uid: r.get(0)?,
            bundle_id,
            title: text(2)?,
            url: text(3)?,
            started_at_ms: r.get::<_, i64>(4)? * 1000,
            ended_at_ms: r.get::<_, i64>(5)? * 1000,
            // A segment that does not say whether it is private is taken as private.
            private: r.get::<_, Option<bool>>(6)?.unwrap_or(true),
            app_type,
        })
    })?;
    rows.collect()
}
