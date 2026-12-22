//! The bridge: hours from the segments a capture already running on this computer keeps in its
//! own file, until brain's own capture takes over. That file is opened to read only, and of it
//! only the segment rows and the kind of each app: a title or an address is held for the pass
//! and written nowhere. Once brain's own capture has closed a segment the bridge reads nothing
//! more: the older capture's rows are moved into the screen store and counted there, once.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use brain_hours::{AppType, Hours, Segment, Switch, countable, record};
use brain_index::db;
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::{Connection, ErrorCode};

use crate::config::Config;
use crate::import::wait_at_gate;
use crate::{hours_lines, sessions};

/// When the last pass that counted ran, in milliseconds. Until one has, a pass reads from the
/// oldest segment.
const SINCE: &str = "bridge_since";

/// The directory's count of its changes, which the store keeps, and what the last pass placed
/// by: that count, the capture's file and every app of a kind other than other. While any differs,
/// a pass reads from the oldest segment again.
const DIRECTORY: &str = "directory_version";
const PLACED_BY: &str = "bridge_placed_by";

/// Why the last pass counted nothing, until one counts again.
const GAP: &str = "bridge_gap";

/// A pass reads again what ended this long before the last one: a session is read once it is
/// quiet, and a decision is quoted after its minute.
const AGAIN_MS: i64 = 24 * 3_600_000;

/// Why a pass counted nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    Missing,
    Locked,
    Unreadable,
    /// The capture's file was read, and the pass failed after: on the rooms, the sessions or
    /// hours' own store.
    Failed,
    /// Hours are on and the config names no capture's file: the 0.8.0 release drops `[hours]`
    /// when it saves the config.
    Unnamed,
}

impl Gap {
    const ALL: [(Gap, &str); 5] = [
        (Gap::Missing, "missing"),
        (Gap::Locked, "locked"),
        (Gap::Unreadable, "unreadable"),
        (Gap::Failed, "failed"),
        (Gap::Unnamed, "unnamed"),
    ];

    fn word(self) -> &'static str {
        let (_, word) = Gap::ALL[self as usize];
        word
    }

    pub fn why(self) -> &'static str {
        match self {
            Gap::Missing => "the capture's file is not there",
            Gap::Locked => "the capture's file is in use",
            Gap::Unreadable => "the capture's file cannot be read",
            Gap::Failed => "the last count failed",
            Gap::Unnamed => "no capture's file is named",
        }
    }
}

/// The gap hours are in while they are on: why the last pass counted nothing, and when a pass
/// last counted.
pub fn kept_gap(hours: &Hours) -> anyhow::Result<Option<(Option<Timestamp>, Gap)>> {
    if !hours.is_on()? {
        return Ok(None);
    }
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
    /// Rows the capture kept in a form no segment has, left out.
    pub unreadable_segments: usize,
    pub unreadable_posts: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Passed {
    /// The config names no capture's file, and hours were never switched on or off.
    Unnamed,
    /// Hours are off, so the file was not opened.
    Off,
    /// brain's own capture counts hours, so the file was not opened.
    Retired,
    Gap(Gap),
    Counted(Counted),
}

impl Passed {
    pub fn said(&self) -> String {
        match self {
            Passed::Unnamed => "hours: no capture's file is named to count from".into(),
            Passed::Off => "hours: off; nothing is counted".into(),
            Passed::Retired => {
                "hours: brain's own capture counts them; the older capture's file is not read"
                    .into()
            }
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
        let Passed::Counted(c) = self else {
            return None;
        };
        let unread = [
            ("segments that could not be read", c.unreadable_segments),
            ("rooms or posts that could not be read", c.unreadable_posts),
        ];
        let said: Vec<String> = unread
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(what, n)| format!("{what} {n}"))
            .collect();
        (!said.is_empty()).then(|| said.join("; "))
    }

    /// What of a pass needs someone: a gap, or what it could not read.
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
    let hours = Hours::open(&dirs.data)?;
    if config.hours.old_capture.is_none() && hours.switch()? == Switch::Unasked {
        return Ok(Passed::Unnamed);
    }
    if !hours.is_on()? {
        return Ok(Passed::Off);
    }
    if brain_screen::took_over(&hours)?.is_some() {
        hours.set_setting(GAP, None)?;
        return Ok(Passed::Retired);
    }
    let Some(old) = &config.hours.old_capture else {
        hours.set_setting(GAP, Some(Gap::Unnamed.word()))?;
        return Ok(Passed::Gap(Gap::Unnamed));
    };
    // Read before the directory is: a change that lands during the pass leaves the counts apart.
    let version = hours.setting(DIRECTORY)?.unwrap_or_default();
    let placed_by = hours.setting(PLACED_BY)?;
    let since = hours.setting(SINCE)?;
    let read = || {
        let conn = open(old)?;
        let kinds = kinds(&conn, &config.hours.terminals).map_err(|e| gap(Some(&e)))?;
        // An app of kind other reads as an app the capture has no row for, so a new one, or one
        // retyped between those two, changes nothing a pass reads.
        let mut hash = DefaultHasher::new();
        for (bundle_id, kind) in &kinds {
            if *kind != Some(AppType::Other) {
                (bundle_id, kind.map(AppType::as_str)).hash(&mut hash);
            }
        }
        let placing_by = format!("{version} {} {:016x}", old.display(), hash.finish());
        let since = since
            .filter(|_| placed_by.as_ref() == Some(&placing_by))
            .and_then(|ms| ms.parse().ok());
        let read = segments(&conn, since, now, &kinds).map_err(|e| gap(Some(&e)))?;
        Ok::<_, Gap>((read, placing_by))
    };
    let ((segments, unreadable_segments), placing_by) = match read() {
        Ok(read) => read,
        Err(gap) => {
            hours.set_setting(GAP, Some(gap.word()))?;
            return Ok(Passed::Gap(gap));
        }
    };
    let counted = (|| {
        let (lines, unreadable_posts) = hours_lines::read(vault, &config.me, &TimeZone::system())?;
        let sessions = sessions::typing(dirs, now)?;
        let signals = hours_lines::signals(&lines, sessions.as_ref());
        let directory = hours.directory()?;
        let now_ms = now.as_millisecond();
        wait_at_gate("BRAIN_TEST_BRIDGE_GATE");
        hours.transaction(|| {
            // Switched off, or taken over, while the pass read: nothing is written.
            if !hours.is_on()? {
                return Ok(Passed::Off);
            }
            if brain_screen::took_over(&hours)?.is_some() {
                return Ok(Passed::Retired);
            }
            let mut counted = Counted {
                segments: segments.len(),
                unreadable_segments,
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
            hours.set_setting(PLACED_BY, Some(&placing_by))?;
            Ok(Passed::Counted(counted))
        })
    })();
    // What was counted before is not current, and hours say so.
    if counted.is_err() {
        hours.set_setting(GAP, Some(Gap::Failed.word()))?;
    }
    counted
}

fn open(old: &Path) -> Result<Connection, Gap> {
    match db::open_read_only(old) {
        Ok(Some(conn)) => Ok(conn),
        Ok(None) => Err(Gap::Missing),
        Err(e) => Err(gap(e.downcast_ref())),
    }
}

fn gap(e: Option<&rusqlite::Error>) -> Gap {
    match e.and_then(rusqlite::Error::sqlite_error_code) {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Gap::Locked,
        _ => Gap::Unreadable,
    }
}

/// The kind of each app, by its bundle id in lowercase, as the capture compares them; `None` for
/// a kind kept in a form no kind has, which leaves that app's segments unread. An app the
/// config's `terminals` names is a terminal whatever the capture keeps.
fn kinds(
    conn: &Connection,
    terminals: &[String],
) -> rusqlite::Result<BTreeMap<String, Option<AppType>>> {
    let mut apps = conn.prepare("SELECT bundle_id, type FROM screen_apps")?;
    let rows = apps.query_map([], |r| {
        let app_type = r
            .get::<_, Option<String>>(1)
            .map(|t| AppType::parse(&t.unwrap_or_default()));
        Ok((r.get::<_, String>(0)?, app_type.ok()))
    })?;
    let mut kinds = BTreeMap::new();
    for row in rows {
        match row {
            Ok((bundle_id, app_type)) => {
                kinds.insert(bundle_id.to_ascii_lowercase(), app_type);
            }
            Err(e @ rusqlite::Error::SqliteFailure(..)) => return Err(e),
            // An app row with no bundle id is no segment's.
            Err(_) => {}
        }
    }
    for terminal in terminals {
        kinds.insert(terminal.to_ascii_lowercase(), Some(AppType::Terminal));
    }
    Ok(kinds)
}

/// The closed segments that ended since the day before `since_ms`, and how many rows were left
/// out because a value in them is not what a segment keeps. A row `countable` refuses is left
/// out unsaid. The capture keeps seconds; hours keep milliseconds.
fn segments(
    conn: &Connection,
    since_ms: Option<i64>,
    now: Timestamp,
    kinds: &BTreeMap<String, Option<AppType>>,
) -> rusqlite::Result<(Vec<Segment>, usize)> {
    let from = since_ms.map_or(0, |ms| (ms - AGAIN_MS).div_euclid(1000));
    let mut stmt = conn.prepare(
        "SELECT uid, bundle_id, title, url, started_at, ended_at, private FROM screen_segments
         WHERE ended_at >= ?1",
    )?;
    let rows = stmt.query_map([from], |r| {
        let (started_at, ended_at) = (r.get::<_, i64>(4)?, r.get::<_, i64>(5)?);
        if !countable(started_at, ended_at, now.as_second()) {
            return Ok(Row::Left);
        }
        let text = |column| {
            Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(column)?.unwrap_or_default())
        };
        let bundle_id = text(1)?;
        let app_type = match kinds.get(&bundle_id.to_ascii_lowercase()) {
            Some(None) => return Ok(Row::Unreadable),
            Some(Some(app_type)) => *app_type,
            None => AppType::Other,
        };
        Ok(Row::Read(Segment {
            uid: r.get(0)?,
            bundle_id,
            title: text(2)?,
            url: text(3)?,
            started_at_ms: started_at * 1000,
            ended_at_ms: ended_at * 1000,
            // A segment that does not say whether it is private is taken as private.
            private: r.get::<_, Option<bool>>(6)?.unwrap_or(true),
            app_type,
        }))
    })?;
    let (mut segments, mut unreadable) = (Vec::new(), 0);
    for row in rows {
        match row {
            Ok(Row::Read(segment)) => segments.push(segment),
            Ok(Row::Left) => {}
            // The file failed, not one row of it.
            Err(e @ rusqlite::Error::SqliteFailure(..)) => return Err(e),
            Ok(Row::Unreadable) | Err(_) => unreadable += 1,
        }
    }
    Ok((segments, unreadable))
}

/// One row of the capture's segments, as a pass takes it.
enum Row {
    Read(Segment),
    /// A value in it is not what a segment keeps.
    Unreadable,
    /// Not time at the screen to count.
    Left,
}
