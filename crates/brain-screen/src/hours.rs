//! Hours from the screen store's closed segments, inside the store's door: each closed segment is
//! placed by `brain_hours::record_decided`, the bridge's own cut and keys, with the directory's
//! rules. A piece the rules leave undecided writes no span, for part 2's model to fill, unless
//! its key held one. A span holds a client, a rule, the kind of app and times: never a title, an
//! address or an app's id.

use std::cell::Cell;
use std::thread;
use std::time::Duration;

use brain_hours::{AppType, Hours, Segment, Signals, countable, record_decided};
use brain_platform::screen::{AppKind, Os, app_kind};

/// When brain's own capture first closed a segment, in milliseconds, kept in the hours store: from
/// then on the bridge reads nothing.
const SINCE: &str = "screen_since";

/// What the store's segments were last placed by in full: the directory's count of its changes
/// and the apps the person counts as terminals. While either differs, or hours were off since,
/// placing again reads every closed segment.
const PLACED_BY: &str = "screen_placed_by";

/// When placing again last ran, in milliseconds.
const PLACED_AT: &str = "screen_placed_at";

/// The placing again under way, by when it began in milliseconds: cleared when it finds hours off.
const PLACING: &str = "screen_placing";

/// How many closed segments one change of placing again places, and how long it lets go of the
/// hours store between two: longer than SQLite waits between its tries for a busy store, so a
/// writer waiting gets in.
const BATCH: usize = 100;
const PAUSE: Duration = Duration::from_millis(150);

/// Placing again reads what ended this long before the last placing, as the bridge does: a
/// session is read once it is quiet, and a decision is quoted after its minute.
const AGAIN_MS: i64 = 24 * 3_600_000;

/// What placing a closed segment needs beyond it: the hours store, which apps the person counts as
/// terminals, and what the person's sessions recorded at a moment (in milliseconds).
pub struct ToHours<'a> {
    pub hours: &'a Hours,
    pub terminals: &'a [String],
    pub signals: &'a dyn Fn(i64) -> anyhow::Result<Signals>,
}

/// A row of the older capture's file being moved in: its id there, the id the bridge keyed its
/// hours by, and the kind that file gave its app.
pub struct Older<'a> {
    pub source_id: i64,
    pub uid: &'a str,
    pub kind: AppType,
}

/// A closed segment as the store keeps it, in seconds. A row moved in keeps its bridge id and
/// older kind.
pub(crate) struct Closed {
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub private: bool,
    pub moved_uid: Option<String>,
    pub moved_kind: Option<String>,
}

/// When brain's own capture took over hours from the bridge, if it has.
pub fn took_over(hours: &Hours) -> anyhow::Result<Option<i64>> {
    Ok(hours.setting(SINCE)?.and_then(|ms| ms.parse().ok()))
}

/// Keeps `at_ms` as the time brain's capture took over, unless it took over earlier.
fn took_over_at(hours: &Hours, at_ms: i64) -> anyhow::Result<()> {
    if took_over(hours)?.is_some_and(|since| since <= at_ms) {
        return Ok(());
    }
    hours.set_setting(SINCE, Some(&at_ms.to_string()))
}

/// Whether hours are on. While they are off nothing is placed and the takeover is not kept,
/// placing again owes every closed segment, and a placing under way keeps no mark.
fn on(hours: &Hours) -> anyhow::Result<bool> {
    if hours.is_on()? {
        return Ok(true);
    }
    owe(hours)?;
    Ok(false)
}

/// Owes a full placing: the mark goes, and a placing under way keeps none of its own.
pub(crate) fn owe(hours: &Hours) -> anyhow::Result<()> {
    hours.set_setting(PLACED_BY, None)?;
    hours.set_setting(PLACING, None)
}

/// What a full placing is made by now.
fn placed_by(to: &ToHours) -> anyhow::Result<String> {
    let version = to.hours.setting("directory_version")?.unwrap_or_default();
    Ok(format!("{version}:{}", to.terminals.join("\n")))
}

/// Places again in batches of at most `BATCH` closed segments, each its own change of the hours
/// store, with `PAUSE` between them, so a close, a delete or the switch waits for one batch at
/// most. `list` gives the closed segments that ended from the second it is given: the day before
/// the last placing, or every one when a full placing is owed; `one` places a segment. What it
/// places by is read before the first batch and kept by the last with when it ran, only if hours
/// stayed on throughout: a placing that finds them off clears the run's mark. Nothing while off.
pub(crate) fn again(
    to: &ToHours,
    now_ms: i64,
    list: impl FnOnce(i64) -> anyhow::Result<Vec<i64>>,
    one: impl Fn(i64) -> anyhow::Result<u32>,
) -> anyhow::Result<u32> {
    let run = now_ms.to_string();
    let start = to.hours.transaction(|| {
        if !on(to.hours)? {
            return Ok(None);
        }
        let by = placed_by(to)?;
        let last = to.hours.setting(PLACED_AT)?;
        let from = match last.and_then(|ms| ms.parse::<i64>().ok()) {
            Some(last) if to.hours.setting(PLACED_BY)? == Some(by.clone()) => {
                (last - AGAIN_MS).div_euclid(1000)
            }
            _ => i64::MIN,
        };
        if from == i64::MIN {
            // Owed in full until a full placing ends: one cut short leaves no older mark that
            // a change taken back would match again.
            to.hours.set_setting(PLACED_BY, None)?;
        }
        to.hours.set_setting(PLACING, Some(&run))?;
        Ok(Some((by, from)))
    })?;
    let Some((by, from)) = start else {
        return Ok(0);
    };
    let ids = list(from)?;
    let batches: Vec<&[i64]> = match ids.is_empty() {
        true => vec![&[]],
        false => ids.chunks(BATCH).collect(),
    };
    let mut placed = 0;
    for (n, batch) in batches.iter().enumerate() {
        if n > 0 {
            thread::sleep(PAUSE);
        }
        placed += to.hours.transaction(|| {
            let mut placed = 0;
            for &id in *batch {
                placed += one(id)?;
            }
            if n + 1 == batches.len() {
                // Asked here too: a last batch whose segments are all gone placed nothing, so
                // nothing in it found hours off.
                let stayed_on = on(to.hours)? && to.hours.setting(PLACING)? == Some(run.clone());
                if stayed_on {
                    to.hours.set_setting(PLACED_BY, Some(&by))?;
                    to.hours.set_setting(PLACED_AT, Some(&run))?;
                }
                to.hours.set_setting(PLACING, None)?;
            }
            Ok(placed)
        })?;
    }
    Ok(placed)
}

/// The kind of app `bundle_id` is: a terminal the person named, else the older file's kind for a
/// row moved from it, else the catalogue's.
fn app_type(bundle_id: &str, older: Option<&str>, terminals: &[String]) -> AppType {
    if terminals.iter().any(|t| t.eq_ignore_ascii_case(bundle_id)) {
        return AppType::Terminal;
    }
    if let Some(kind) = older {
        return AppType::parse(kind);
    }
    match app_kind(Os::HERE, bundle_id) {
        Some(AppKind::Terminal) => AppType::Terminal,
        Some(AppKind::Editor) => AppType::Editor,
        Some(AppKind::Browser(_)) => AppType::Browser,
        _ => AppType::Other,
    }
}

/// `seg` as the rules read it, keyed by `uid`, in milliseconds.
fn segment(to: &ToHours, uid: String, seg: &Closed) -> Segment {
    Segment {
        uid,
        bundle_id: seg.bundle_id.clone(),
        title: seg.title.clone(),
        url: seg.url.clone(),
        started_at_ms: seg.started_at * 1000,
        ended_at_ms: seg.ended_at * 1000,
        private: seg.private,
        app_type: app_type(&seg.bundle_id, seg.moved_kind.as_deref(), to.terminals),
    }
}

/// Places `seg` under `<prefix>:<uid>:<piece start>`, the pieces the rules decide, and those whose
/// key held a span. How many spans were placed on a client.
fn place(to: &ToHours, prefix: &str, seg: &Segment, now_ms: i64) -> anyhow::Result<u32> {
    let directory = to.hours.directory()?;
    let recorded = record_decided(seg, prefix, &directory, to.hours, now_ms, to.signals)?;
    Ok(recorded.placed)
}

/// The prefix of the keys of brain's own segments' spans, and of those of rows moved in.
const OWN: &str = "seg:screen";
const MOVED: &str = "seg:old";

/// What every key `placed` puts segment `id`'s spans under starts with, before its `:`.
pub(crate) fn keys_of(id: i64, moved_uid: Option<&str>) -> String {
    match moved_uid {
        None => format!("{OWN}:{id}"),
        Some(uid) => format!("{MOVED}:{uid}"),
    }
}

/// `placed` for a delete, which needs nothing the rules read: a segment whose signals cannot be
/// read is left unplaced, its spans before the range as the cut left them, and a full placing is
/// owed, so a later one places it; brain's own still keeps when brain's capture took over.
/// Whether it was owed; a failure of the hours store is returned.
pub(crate) fn placed_or_owed(
    to: &ToHours,
    id: i64,
    seg: &Closed,
    now_ms: i64,
) -> anyhow::Result<bool> {
    let unread = Cell::new(false);
    let signals = |ms| (to.signals)(ms).inspect_err(|_| unread.set(true));
    let read = ToHours {
        signals: &signals,
        ..*to
    };
    match placed(&read, id, seg, now_ms) {
        Err(_) if unread.get() => {
            if seg.moved_uid.is_none() {
                took_over_at(to.hours, seg.started_at * 1000)?;
            }
            owe(to.hours)?;
            Ok(true)
        }
        placed => placed.map(|_| false),
    }
}

/// Places closed segment `id` in one change of the hours store. Brain's own is keyed by `id` and
/// keeps when brain's capture took over. A row moved in is keyed as the bridge keyed it, so it is
/// counted once: one `countable` refuses places nothing, and one that runs past the takeover is
/// cut there, since what follows is brain's own. Nothing while hours are off.
pub(crate) fn placed(to: &ToHours, id: i64, seg: &Closed, now_ms: i64) -> anyhow::Result<u32> {
    if !on(to.hours)? {
        return Ok(0);
    }
    to.hours.transaction(|| match &seg.moved_uid {
        None => {
            let seg = segment(to, id.to_string(), seg);
            let placed = place(to, OWN, &seg, now_ms)?;
            took_over_at(to.hours, seg.started_at_ms)?;
            Ok(placed)
        }
        Some(uid) => {
            if !countable(seg.started_at, seg.ended_at, now_ms.div_euclid(1000)) {
                return Ok(0);
            }
            let mut seg = segment(to, uid.clone(), seg);
            if let Some(since) = took_over(to.hours)? {
                seg.ended_at_ms = seg.ended_at_ms.min(since);
            }
            place(to, MOVED, &seg, now_ms)
        }
    })
}
